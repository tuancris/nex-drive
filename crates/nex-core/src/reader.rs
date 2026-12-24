//! Blocking, seekable reads from a file on the channel, for programs that pull data at their own pace
//! (Explorer copying a file dragged out of the app).
use crate::engine::{Engine, Inner, safe_id};
use crate::lang::t;
use crate::model::*;
use crate::remote::RemoteErr;
use crate::store::FileInfo;
use anyhow::{Result, anyhow, bail};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

/// Parts requested ahead of the reader.
const AHEAD: usize = 8;

pub struct Reader {
    me: Arc<Inner>,
    rt: Handle,
    f: Arc<FileInfo>,
    chunk: u64,
    queue: VecDeque<(u64, JoinHandle<Result<Vec<u8>>>)>,
    now: Option<(u64, Vec<u8>)>,
    /// Hash of everything before `hashed`. Only a front-to-back read can be verified.
    hash: blake3::Hasher,
    hashed: u64,
}

impl Engine {
    pub fn reader(&self, id: &str) -> Result<Reader> {
        let f = self.inner.store.file(id)?.ok_or(RemoteErr::NotFound)?;
        if !f.complete {
            bail!("{}", t("File chưa tải lên đủ các phần", "Some parts of this file are missing"));
        }
        let chunk = plain_chunk(f.item.enc);
        Ok(Reader {
            me: self.inner.clone(),
            rt: self.rt.clone(),
            f: Arc::new(f),
            chunk,
            queue: VecDeque::new(),
            now: None,
            hash: blake3::Hasher::new(),
            hashed: 0,
        })
    }

    /// Everything under `ids` with its relative path (`folder\file`), parents before children.
    pub fn tree(&self, ids: &[Id]) -> Result<Vec<(String, Item)>> {
        let store = &self.inner.store;
        let mut out = vec![];
        let mut taken = HashSet::new();
        let mut todo = VecDeque::new();
        for id in ids {
            if let Some(i) = store.item(id)? {
                todo.push_back((String::new(), i));
            }
        }
        while let Some((dir, it)) = todo.pop_front() {
            let name = safe_name(&it.name);
            let (stem, e) = match name.rsplit_once('.') {
                Some((s, e)) if !it.is_folder() && !s.is_empty() => (s.to_string(), format!(".{e}")),
                _ => (name.clone(), String::new()),
            };
            let mut path = format!("{dir}{name}");
            let mut n = 2;
            while !taken.insert(path.to_lowercase()) {
                path = format!("{dir}{stem} ({n}){e}");
                n += 1;
            }
            if it.is_folder() {
                for c in store.children(&it.id)? {
                    todo.push_back((format!("{path}\\"), c));
                }
            } else if !safe_id(&it.id) {
                continue;
            }
            out.push((path, it));
        }
        Ok(out)
    }
}

impl Reader {
    pub fn size(&self) -> u64 {
        self.f.item.size
    }

    fn fetch(&self, i: u64) -> (u64, JoinHandle<Result<Vec<u8>>>) {
        let (me, f) = (self.me.clone(), self.f.clone());
        (i, self.rt.spawn(async move { me.read_chunk(&f, i, crate::engine::Kind::View).await }))
    }
    fn drop_queue(&mut self) {
        for (_, h) in self.queue.drain(..) {
            h.abort();
        }
    }

    fn load(&mut self, i: u64) -> Result<()> {
        if self.now.as_ref().is_some_and(|n| n.0 == i) {
            return Ok(());
        }
        if self.queue.front().is_some_and(|q| q.0 != i) {
            self.drop_queue();
        }
        let last = self.size().div_ceil(self.chunk);
        let mut next = self.queue.back().map_or(i, |q| q.0 + 1);
        while self.queue.len() < AHEAD && next < last {
            let j = self.fetch(next);
            self.queue.push_back(j);
            next += 1;
        }
        let (_, h) = self.queue.pop_front().ok_or_else(|| anyhow!("range"))?;
        let b = self.rt.block_on(h)??;
        if b.len() as u64 != self.chunk.min(self.size() - i * self.chunk) {
            bail!("{}", t("Dữ liệu tải về bị thiếu", "Downloaded data is short"));
        }
        if self.hashed == i * self.chunk {
            self.hash.update(&b);
            self.hashed += b.len() as u64;
            if self.hashed == self.size() && !self.f.hash.is_empty() && self.hash.finalize().to_hex().as_str() != self.f.hash {
                bail!("{}", t("Sai mã kiểm tra, hãy tải lại", "Checksum mismatch, download again"));
            }
        }
        self.now = Some((i, b));
        Ok(())
    }

    /// Fills `buf` from `pos` and returns the number of bytes, which is short only at the end of the file.
    /// Blocks: never call it from a tokio thread.
    pub fn read(&mut self, pos: u64, buf: &mut [u8]) -> Result<usize> {
        let mut n = 0;
        while n < buf.len() && pos + (n as u64) < self.size() {
            let at = pos + n as u64;
            self.load(at / self.chunk)?;
            let data = &self.now.as_ref().unwrap().1[(at % self.chunk) as usize..];
            let k = data.len().min(buf.len() - n);
            buf[n..n + k].copy_from_slice(&data[..k]);
            n += k;
        }
        Ok(n)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.drop_queue();
    }
}
