//! Compares a folder on this device with one in the vault, byte for byte, before the user deletes anything.
use crate::engine::{Event, Inner, Kind};
use crate::lang::t;
use crate::model::*;
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::task::JoinSet;

#[derive(Clone, Debug, Default)]
pub struct Check {
    pub folder: Id,
    pub path: PathBuf,
    /// Bytes read so far and in total. Finished when `finished` is set.
    pub done: u64,
    pub total: u64,
    pub finished: bool,
    pub error: String,
    /// Files that are safely in the vault, and their size.
    pub ok: u32,
    pub bytes: u64,
    /// Relative paths that are not in the vault, differ from it, or whose message is gone from the channel.
    pub missing: Vec<String>,
    pub differ: Vec<String>,
    pub gone: Vec<String>,
    /// The entries that point to those missing messages.
    pub dead: Vec<Id>,
    /// Empty files, which Telegram does not accept.
    pub empty: u32,
    /// Could not be read here.
    pub unread: Vec<String>,
}
impl Check {
    pub fn all_there(&self) -> bool {
        self.finished && self.error.is_empty() && self.missing.len() + self.differ.len() + self.gone.len() + self.unread.len() == 0
    }
}

fn list(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf, u64)>) -> std::io::Result<()> {
    for d in std::fs::read_dir(dir)? {
        let d = d?;
        let m = std::fs::symlink_metadata(d.path())?;
        let name = format!("{rel}{}", crate::model::disk_name(&d.file_name()));
        if m.is_symlink() || crate::model::litter(&d.file_name()) {
            continue; // uploads skip them too
        }
        if m.is_dir() {
            list(&d.path(), &format!("{name}/"), out)?;
        } else {
            out.push((name, d.path(), m.len()));
        }
    }
    Ok(())
}

impl Inner {
    /// Size of every file message between the first and last of `msgs` that still exists.
    async fn present(&self, msgs: &HashSet<i32>) -> Result<HashMap<i32, u64>> {
        let (Some(lo), Some(hi)) = (msgs.iter().min(), msgs.iter().max()) else { return Ok(HashMap::new()) };
        let mut out = HashMap::new();
        let mut before = hi + 1;
        loop {
            let page = self.call(Kind::Other, || self.remote.history(lo - 1, before)).await?;
            let Some(last) = page.last().map(|m| m.id) else { break };
            out.extend(page.into_iter().filter_map(|m| Some((m.id, m.file?.1))));
            if last <= *lo {
                break;
            }
            before = last;
        }
        Ok(out)
    }

    pub(crate) async fn check(self: &Arc<Self>, folder: Id, path: PathBuf) {
        let mut c = Check { folder, path, ..Default::default() };
        if let Err(e) = self.compare(&mut c).await {
            c.error = e.to_string();
        }
        c.finished = true;
        self.emit(Event::Check(c));
    }

    async fn compare(self: &Arc<Self>, c: &mut Check) -> Result<()> {
        self.emit(Event::Check(c.clone()));
        let root = c.path.clone();
        let mut here = tokio::task::spawn_blocking(move || {
            let mut v = vec![];
            list(&root, "", &mut v).map(|_| v)
        })
        .await??;
        here.sort();
        if here.is_empty() {
            bail!("{}", t("Thư mục này không có file nào", "There are no files in this folder"));
        }
        // Newest first, so that the current version of a name wins.
        let mut there: HashMap<String, Vec<crate::store::FileInfo>> = HashMap::new();
        let mut by_hash: HashMap<String, Vec<Id>> = HashMap::new();
        let mut todo = vec![(String::new(), c.folder.clone(), 0)];
        while let Some((rel, id, depth)) = todo.pop() {
            for it in self.store.children(&id)? {
                let name = format!("{rel}{}", it.name);
                if it.is_folder() {
                    if depth < 256 {
                        todo.push((format!("{name}/"), it.id, depth + 1));
                    }
                } else if let Some(f) = self.store.file(&it.id)? {
                    by_hash.entry(f.hash.clone()).or_default().push(it.id.clone());
                    there.entry(name.to_lowercase()).or_default().push(f);
                }
            }
        }
        let msgs = there.values().flatten().flat_map(|f| f.vols.iter().map(|v| v.msg)).collect();
        let present = self.present(&msgs).await?;
        let safe = |f: &crate::store::FileInfo| f.complete && f.vols.iter().all(|v| present.get(&v.msg) == Some(&v.size));
        let safe_hashes: HashSet<String> =
            there.values().flatten().filter(|f| safe(f)).map(|f| f.hash.clone()).filter(|h| !h.is_empty()).collect();

        c.total = here.iter().map(|x| x.2).sum();
        let mut js = JoinSet::new();
        let mut files = here.into_iter();
        let mut shown = std::time::Instant::now();
        loop {
            // Several at once keep an SSD busy without making a hard disk seek too much.
            while js.len() < 3 {
                let Some((name, path, size)) = files.next() else { break };
                js.spawn(async move { (name, size, crate::transfer::hash_file(path, |p| std::fs::File::open(p)).await) });
            }
            let Some(r) = js.join_next().await else { break };
            let (name, size, hash) = r?;
            c.done += size;
            let known = there.get(&name.to_lowercase());
            match hash {
                _ if size == 0 => c.empty += 1,
                Err(_) => c.unread.push(name),
                // The same contents under another name in this folder count too.
                Ok(h) if safe_hashes.contains(&h) => {
                    c.ok += 1;
                    c.bytes += size;
                }
                Ok(h) if by_hash.contains_key(&h) => {
                    c.gone.push(name);
                    c.dead.extend(by_hash.remove(&h).unwrap_or_default());
                }
                Ok(_) if known.is_some() => c.differ.push(name),
                Ok(_) => c.missing.push(name),
            }
            if shown.elapsed().as_millis() > 200 {
                shown = std::time::Instant::now();
                self.emit(Event::Check(c.clone()));
            }
        }
        for v in [&mut c.missing, &mut c.differ, &mut c.gone, &mut c.unread] {
            v.sort();
        }
        Ok(())
    }

    /// Uploads what a check found missing, into the matching folders.
    pub(crate) fn complete(&self, c: &Check) -> Result<()> {
        // A file whose message is gone still has an entry, which would make the upload look like a duplicate.
        if !c.dead.is_empty() {
            self.commit(vec![Op::Trash { ids: c.dead.clone(), ts: now() }])?;
        }
        let docs = c.missing.iter().chain(&c.differ).chain(&c.gone).filter_map(|n| {
            let path = c.path.join(n);
            let size = std::fs::metadata(&path).ok()?.len();
            let mut dirs: Vec<String> = n.split('/').map(Into::into).collect();
            let name = dirs.pop()?;
            Some(crate::engine::DocIn { path: path.to_string_lossy().into_owned(), name, dirs, size })
        });
        self.enqueue_docs(docs.collect(), c.folder.clone())
    }
}
