//! Posts finished uploads to the channel, in groups when several are ready.
//! Uploading data and posting messages have separate limits on Telegram: while posting has to wait, uploads continue.
use crate::engine::{Inner, Kind, NET_TRIES, net_delay};
use crate::remote::*;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

/// How long the first file waits for others that are still uploading.
const LINGER: Duration = Duration::from_millis(800);

struct Letter {
    out: Outgoing,
    /// Its group was rejected, so it goes alone and one bad file cannot block the rest.
    alone: bool,
    reply: oneshot::Sender<RResult<Option<i32>>>,
}

#[derive(Default)]
pub struct Mail {
    queue: Mutex<VecDeque<Letter>>,
    more: Notify,
    /// Files whose data is on Telegram and that only wait to be posted.
    pub waiting: AtomicUsize,
    /// Every running file, the waiting ones included.
    pub busy: AtomicUsize,
}

/// Counts a file as waiting instead of transferring, also when its task is aborted.
pub struct Waiting<'a>(&'a Inner);
impl<'a> Waiting<'a> {
    pub fn new(i: &'a Inner) -> Self {
        i.mail.waiting.fetch_add(1, Ordering::SeqCst);
        i.work.notify_one(); // another file can start
        Waiting(i)
    }
}
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.mail.waiting.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Mail {
    fn len(&self) -> usize {
        let mut q = self.queue.lock();
        q.retain(|l| !l.reply.is_closed()); // paused or canceled
        q.len()
    }
    fn take(&self) -> Vec<Letter> {
        let mut q = self.queue.lock();
        q.retain(|l| !l.reply.is_closed());
        let n = q.iter().take(GROUP_MAX).take_while(|l| !l.alone).count().max(1);
        let n = n.min(q.len());
        q.drain(..n).collect()
    }
    fn put_back(&self, v: Vec<Letter>) {
        let mut q = self.queue.lock();
        for l in v.into_iter().rev() {
            q.push_front(l);
        }
    }
}

impl Inner {
    /// Queues a document and waits until it is posted. `None`: posted, but its message ID is unknown.
    pub(crate) async fn post(&self, out: Outgoing) -> RResult<Option<i32>> {
        let (reply, rx) = oneshot::channel();
        self.mail.queue.lock().push_back(Letter { out, alone: false, reply });
        self.mail.more.notify_one();
        rx.await.unwrap_or_else(|_| Err(RemoteErr::Net("closed".into())))
    }

    pub(crate) async fn mailer(self: &Arc<Self>) {
        let m = &self.mail;
        let mut tries = 0;
        loop {
            if m.len() == 0 {
                m.more.notified().await;
                let _ = tokio::time::timeout(LINGER, async {
                    while m.len() < GROUP_MAX && m.busy.load(Ordering::SeqCst) > m.waiting.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await;
            }
            self.ready(Kind::Send).await;
            self.pace().await;
            // The parent folder must be in the journal before the file, so other devices always see the parent first.
            let pushed = self.push().await;
            let group = m.take();
            if group.is_empty() {
                continue;
            }
            if let Err(e) = pushed {
                let e = e.downcast().unwrap_or_else(|e| RemoteErr::Other(e.to_string()));
                for l in group {
                    let _ = l.reply.send(Err(e.clone()));
                }
                continue;
            }
            let outs: Vec<Outgoing> = group.iter().map(|l| l.out.clone()).collect();
            match self.once(Kind::Send, self.remote.send_group(&outs)).await {
                Ok(ids) => {
                    tries = 0;
                    self.sent(group.len() as u64);
                    for (l, id) in group.into_iter().zip(ids) {
                        let _ = l.reply.send(Ok(id));
                    }
                }
                // Nothing was posted. By the next turn the group may be fuller, or some files canceled.
                Err(RemoteErr::Flood(_)) => m.put_back(group),
                Err(RemoteErr::Net(_)) if tries < NET_TRIES => {
                    tries += 1;
                    m.put_back(group);
                    tokio::time::sleep(net_delay(tries)).await;
                }
                // One bad file rejects the whole group, and so does one already posted before a network drop.
                Err(e) if group.len() > 1 && !matches!(e, RemoteErr::Net(_)) => {
                    m.put_back(group.into_iter().map(|l| Letter { alone: true, ..l }).collect());
                }
                Err(e) => {
                    tries = 0;
                    for l in group {
                        let _ = l.reply.send(if matches!(e, RemoteErr::Duplicate) { Ok(None) } else { Err(e.clone()) });
                    }
                }
            }
        }
    }
}
