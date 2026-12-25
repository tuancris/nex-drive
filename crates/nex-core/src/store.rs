//! SQLite projection of the channel. If this file is lost it can be rebuilt from the channel.
use crate::model::*;
use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS nodes(
  id TEXT PRIMARY KEY, parent TEXT NOT NULL, cat INTEGER NOT NULL, name TEXT NOT NULL, fold TEXT NOT NULL,
  size INTEGER NOT NULL DEFAULT 0, mtime INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL DEFAULT 0,
  hash TEXT NOT NULL DEFAULT '', enc INTEGER NOT NULL DEFAULT 0, vols INTEGER NOT NULL DEFAULT 0,
  starred INTEGER NOT NULL DEFAULT 0, trashed INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS nodes_parent ON nodes(parent);
CREATE INDEX IF NOT EXISTS nodes_trashed ON nodes(trashed) WHERE trashed > 0;
CREATE TABLE IF NOT EXISTS vols(node TEXT NOT NULL, idx INTEGER NOT NULL, msg INTEGER NOT NULL, size INTEGER NOT NULL,
  PRIMARY KEY(node, idx)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS albums(id TEXT PRIMARY KEY, name TEXT NOT NULL, created INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS album_items(album TEXT NOT NULL, node TEXT NOT NULL, PRIMARY KEY(album, node)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS outbox(seq INTEGER PRIMARY KEY AUTOINCREMENT, j TEXT NOT NULL, rid INTEGER NOT NULL,
  ops TEXT NOT NULL, sent INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS doomed(msg INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS transfers(id INTEGER PRIMARY KEY AUTOINCREMENT, up INTEGER NOT NULL, node TEXT NOT NULL,
  path TEXT NOT NULL, parent TEXT NOT NULL DEFAULT '', name TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,
  mtime INTEGER NOT NULL DEFAULT 0, hash TEXT NOT NULL DEFAULT '', enc INTEGER NOT NULL DEFAULT 0,
  replace INTEGER NOT NULL DEFAULT 0, state INTEGER NOT NULL DEFAULT 0, done INTEGER NOT NULL DEFAULT 0,
  error TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS transfers_state ON transfers(state);
CREATE TABLE IF NOT EXISTS tparts(transfer INTEGER NOT NULL, vol INTEGER NOT NULL, file_id INTEGER NOT NULL,
  rid INTEGER NOT NULL, bits BLOB NOT NULL, msg INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(transfer, vol)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS backups(id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL UNIQUE, folder TEXT NOT NULL,
  last INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS backup_files(backup INTEGER NOT NULL, path TEXT NOT NULL, size INTEGER NOT NULL,
  mtime INTEGER NOT NULL, PRIMARY KEY(backup, path)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS previews(node TEXT PRIMARY KEY, msg INTEGER NOT NULL, enc INTEGER NOT NULL,
  toff INTEGER NOT NULL, tlen INTEGER NOT NULL, poff INTEGER NOT NULL, plen INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS previews_msg ON previews(msg);
CREATE TABLE IF NOT EXISTS sources(node TEXT PRIMARY KEY, path TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS prev_todo(node TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS fkeys(node TEXT PRIMARY KEY, key TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS shares(id TEXT PRIMARY KEY, ts INTEGER NOT NULL, data TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS share_items(share TEXT NOT NULL, seq INTEGER NOT NULL, node TEXT NOT NULL, size INTEGER NOT NULL,
  state INTEGER NOT NULL, PRIMARY KEY(share, seq)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS share_errors(share TEXT PRIMARY KEY, error TEXT NOT NULL) WITHOUT ROWID;
PRAGMA user_version = 1;
";

/// Every item in the trash, including descendants of deleted folders.
const DEAD: &str = "WITH RECURSIVE dead(id) AS (SELECT id FROM nodes WHERE trashed > 0
  UNION SELECT n.id FROM nodes n JOIN dead d ON n.parent = d.id) ";
const COLS: &str = "n.id, n.parent, n.cat, n.name, n.size, n.mtime, n.created, n.starred, n.trashed, n.enc";
/// Hides multi-part files whose parts are not all on the channel yet (upload in progress).
const WHOLE: &str = "(n.vols <= 1 OR (SELECT COUNT(*) FROM vols v WHERE v.node = n.id) = n.vols)";
/// Every part has a known message.
const READY: &str = "n.vols > 0 AND (SELECT COUNT(*) FROM vols v WHERE v.node = n.id) = n.vols";
const MAX_DEPTH: usize = 256;

pub struct Store(Mutex<Connection>);

#[derive(Serialize, Deserialize)]
pub struct SnapNode {
    pub i: Id,
    pub p: Id,
    pub f: bool,
    pub n: String,
    pub s: u64,
    pub m: i64,
    pub c: i64,
    pub h: String,
    pub e: bool,
    pub t: i64,
    pub x: bool,
    pub v: u32,
    /// (index, message, size)
    pub l: Vec<(u32, i32, u64)>,
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub nodes: Vec<SnapNode>,
    pub albums: Vec<(Id, String, i64)>,
    pub items: Vec<(Id, Id)>,
    /// Missing in snapshots written before 0.4.3.
    #[serde(default)]
    pub previews: Vec<(i32, bool, Prev)>,
    /// Missing before 0.6.
    #[serde(default)]
    pub keys: Vec<(Id, String)>,
    #[serde(default)]
    pub shares: Vec<Share>,
}

#[derive(Clone, Debug)]
pub struct Vol {
    pub msg: i32,
    pub size: u64,
}
#[derive(Clone, Debug)]
pub struct FileInfo {
    pub item: Item,
    pub hash: String,
    pub vols: Vec<Vol>,
    pub complete: bool,
}

#[derive(Clone, Debug)]
pub struct TRow {
    pub id: i64,
    pub up: bool,
    pub node: Id,
    pub path: String,
    pub parent: Id,
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
    pub enc: bool,
    pub replace: bool,
}
#[derive(Clone, Debug)]
pub struct TPart {
    pub file_id: i64,
    pub rid: i64,
    pub bits: Vec<u8>,
    pub msg: i32,
}

fn item(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: r.get(0)?,
        parent: r.get(1)?,
        cat: Cat::from_u8(r.get(2)?),
        name: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        mtime: r.get(5)?,
        created: r.get(6)?,
        starred: r.get(7)?,
        trashed: r.get(8)?,
        enc: r.get(9)?,
    })
}

fn get(c: &Connection, id: &str) -> rusqlite::Result<Option<Item>> {
    c.query_row(&format!("SELECT {COLS} FROM nodes n WHERE id = ?1"), [id], item).optional()
}

/// Whether `a` is on the path from `node` to the root (including `node` itself).
fn is_ancestor(c: &Connection, a: &str, node: &str) -> rusqlite::Result<bool> {
    let mut cur = node.to_string();
    for _ in 0..MAX_DEPTH {
        if cur == a {
            return Ok(true);
        }
        match c.query_row("SELECT parent FROM nodes WHERE id = ?1", [&cur], |r| r.get::<_, String>(0)).optional()? {
            Some(p) if !p.is_empty() => cur = p,
            _ => return Ok(false),
        }
    }
    Ok(true)
}

fn subtree(c: &Connection, id: &str) -> rusqlite::Result<Vec<Id>> {
    c.prepare_cached(
        "WITH RECURSIVE s(id) AS (SELECT id FROM nodes WHERE id = ?1
         UNION SELECT n.id FROM nodes n JOIN s ON n.parent = s.id) SELECT id FROM s",
    )?
    .query_map([id], |r| r.get(0))?
    .collect()
}

/// Applies one operation. Returns `true` if it was rejected for creating a folder cycle.
fn apply(c: &Connection, op: &Op) -> rusqlite::Result<bool> {
    let mut rejected = false;
    match op {
        Op::Mkdir { id, name, parent, ts } => {
            c.execute(
                "INSERT OR IGNORE INTO nodes(id, parent, cat, name, fold, mtime, created) VALUES(?1,?2,0,?3,?4,?5,?5)",
                params![id, parent, name, fold(name), ts],
            )?;
        }
        Op::Move { ids, parent } => {
            for id in ids {
                if !parent.is_empty() && is_ancestor(c, id, parent)? {
                    rejected = true;
                } else {
                    c.execute("UPDATE nodes SET parent = ?2 WHERE id = ?1", params![id, parent])?;
                }
            }
        }
        Op::Rename { id, name } => {
            c.execute(
                "UPDATE nodes SET name = ?2, fold = ?3, cat = CASE cat WHEN 0 THEN 0 ELSE ?4 END WHERE id = ?1",
                params![id, name, fold(name), Cat::of(name) as u8],
            )?;
        }
        Op::Star { ids, on } => {
            for id in ids {
                c.execute("UPDATE nodes SET starred = ?2 WHERE id = ?1", params![id, on])?;
            }
        }
        Op::Trash { ids, ts } => {
            for id in ids {
                c.execute("UPDATE nodes SET trashed = ?2 WHERE id = ?1", params![id, ts])?;
            }
        }
        Op::Purge { ids } => {
            for root in ids {
                for id in subtree(c, root)? {
                    c.execute("INSERT OR IGNORE INTO doomed SELECT msg FROM vols WHERE node = ?1", [&id])?;
                    c.execute("DELETE FROM vols WHERE node = ?1", [&id])?;
                    c.execute("DELETE FROM album_items WHERE node = ?1", [&id])?;
                    let pack: Option<i32> = c.query_row("SELECT msg FROM previews WHERE node = ?1", [&id], |r| r.get(0)).optional()?;
                    if let Some(m) = pack {
                        c.execute("DELETE FROM previews WHERE node = ?1", [&id])?;
                        // The pack goes with its last file.
                        c.execute(
                            "INSERT OR IGNORE INTO doomed SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM previews WHERE msg = ?1)
                             AND NOT EXISTS(SELECT 1 FROM vols WHERE msg = ?1)",
                            [m],
                        )?;
                    }
                    c.execute("DELETE FROM prev_todo WHERE node = ?1", [&id])?;
                    c.execute("DELETE FROM sources WHERE node = ?1", [&id])?;
                    c.execute("DELETE FROM fkeys WHERE node = ?1", [&id])?;
                    c.execute("DELETE FROM nodes WHERE id = ?1", [&id])?;
                }
            }
        }
        Op::Album { id, name, ts } => {
            c.execute(
                "INSERT INTO albums VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET name = excluded.name",
                params![id, name, ts],
            )?;
        }
        Op::AlbumDel { id } => {
            c.execute("DELETE FROM albums WHERE id = ?1", [id])?;
            c.execute("DELETE FROM album_items WHERE album = ?1", [id])?;
        }
        Op::AlbumItems { id, ids, on } => {
            let sql = if *on {
                "INSERT OR IGNORE INTO album_items VALUES(?1,?2)"
            } else {
                "DELETE FROM album_items WHERE album = ?1 AND node = ?2"
            };
            for n in ids {
                c.execute(sql, [id, n])?;
            }
        }
        Op::Key(k) => {
            // The first key in the journal wins; otherwise two devices enabling it at once would end up with different keys.
            c.execute("INSERT OR IGNORE INTO meta VALUES('key', ?1)", [serde_json::to_string(k).unwrap()])?;
        }
        Op::Previews { msg, enc, items } => {
            for p in items {
                put_preview(c, *msg, *enc, p)?;
            }
        }
        Op::FileKeys { keys } => {
            for (id, k) in keys {
                c.execute("INSERT OR IGNORE INTO fkeys VALUES(?1,?2)", [id, k])?;
            }
        }
        Op::Share(s) => put_share(c, s)?,
        Op::ShareDel { id } => {
            for t in ["shares WHERE id", "share_items WHERE share", "share_errors WHERE share"] {
                c.execute(&format!("DELETE FROM {t} = ?1"), [id])?;
            }
        }
        Op::Unknown => {}
    }
    Ok(rejected)
}

fn put_share(c: &Connection, s: &Share) -> rusqlite::Result<()> {
    c.execute("INSERT OR REPLACE INTO shares VALUES(?1,?2,?3)", params![s.id, s.ts, serde_json::to_string(s).unwrap()])?;
    Ok(())
}

fn put_preview(c: &Connection, msg: i32, enc: bool, p: &Prev) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT OR REPLACE INTO previews SELECT ?1,?2,?3,?4,?5,?6,?7 WHERE EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
    )?
    .execute(params![p.0, msg, enc, p.1, p.2, p.3, p.4])?;
    Ok(())
}

fn apply_file(c: &Connection, m: &FileMeta, msg: i32, wire: u64) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO nodes(id,parent,cat,name,fold,size,mtime,created,hash,enc,vols)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            m.id, m.parent, Cat::of(&m.name) as u8, m.name, fold(&m.name), m.size as i64, m.mtime, m.ts, m.hash, m.enc,
            m.n
        ],
    )?;
    c.execute("INSERT OR IGNORE INTO vols VALUES(?1,?2,?3,?4)", params![m.id, m.i, msg, wire as i64])?;
    Ok(())
}

fn shares(c: &Connection) -> Result<Vec<Share>> {
    let v: Vec<String> = c.prepare_cached("SELECT data FROM shares ORDER BY ts DESC, id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v.iter().filter_map(|s| serde_json::from_str(s).ok()).collect())
}

/// A decrypted message, ready to be applied to the store.
pub enum Entry {
    Journal(Journal),
    File(FileMeta, u64),
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-8000;")?;
        c.execute_batch(SCHEMA)?;
        // Up to 0.4.0 transfers had no time.
        let timed: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('transfers') WHERE name = 'at')", [], |r| r.get(0))?;
        if !timed {
            c.execute_batch("ALTER TABLE transfers ADD COLUMN at INTEGER NOT NULL DEFAULT 0")?;
        }
        c.execute("UPDATE transfers SET state = 0 WHERE state = 1", [])?;
        // Up to 0.4.2 only the transfer list knew where a file came from, and files had no small copies.
        if c.execute("INSERT OR IGNORE INTO meta VALUES('sources', '1')", [])? > 0 {
            c.execute_batch(
                "INSERT OR REPLACE INTO sources SELECT node,path,size,mtime FROM transfers WHERE up = 1 AND state = 3 AND node <> '';
                 INSERT OR IGNORE INTO prev_todo SELECT node FROM transfers WHERE up = 1 AND state = 3 AND node <> '';",
            )?;
        }
        Ok(Store(Mutex::new(c)))
    }

    pub fn meta(&self, k: &str) -> Result<Option<String>> {
        Ok(self.0.lock().query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0)).optional()?)
    }
    pub fn set_meta(&self, k: &str, v: &str) -> Result<()> {
        self.0.lock().execute("INSERT OR REPLACE INTO meta VALUES(?1,?2)", [k, v])?;
        Ok(())
    }
    pub fn cursor(&self) -> Result<i32> {
        Ok(self.meta("cursor")?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }
    pub fn key_info(&self) -> Result<Option<KeyInfo>> {
        Ok(self.meta("key")?.and_then(|v| serde_json::from_str(&v).ok()))
    }

    // ---- journal ----

    /// Applies locally and queues for writing to the channel, in a single transaction.
    pub fn commit(&self, ops: Vec<Op>) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        // Split up so a message never exceeds 4096 characters, even when encrypted.
        let mut small = Vec::new();
        for op in ops {
            let split = |ids: Vec<Id>, f: &dyn Fn(Vec<Id>) -> Op| ids.chunks(60).map(|c| f(c.to_vec())).collect::<Vec<_>>();
            small.extend(match op {
                Op::Move { ids, parent } => split(ids, &|ids| Op::Move { ids, parent: parent.clone() }),
                Op::Star { ids, on } => split(ids, &|ids| Op::Star { ids, on }),
                Op::Trash { ids, ts } => split(ids, &|ids| Op::Trash { ids, ts }),
                Op::Purge { ids } => split(ids, &|ids| Op::Purge { ids }),
                Op::AlbumItems { id, ids, on } => split(ids, &|ids| Op::AlbumItems { id: id.clone(), ids, on }),
                o => vec![o],
            });
        }
        let mut batch: Vec<Op> = Vec::new();
        let mut len = 0;
        let flush = |b: &mut Vec<Op>| -> Result<()> {
            if !b.is_empty() {
                tx.execute(
                    "INSERT INTO outbox(j,rid,ops) VALUES(?1,?2,?3)",
                    params![new_id(), random_i64(), serde_json::to_string(b)?],
                )?;
                b.clear();
            }
            Ok(())
        };
        for op in small {
            apply(&tx, &op)?;
            let n = serde_json::to_string(&op)?.len();
            // The operation that enables the key must go alone because its message is not encrypted.
            if len + n > 2400 || matches!(op, Op::Key(_)) {
                flush(&mut batch)?;
                len = 0;
            }
            batch.push(op);
            len += n + 1;
        }
        flush(&mut batch)?;
        tx.commit()?;
        Ok(())
    }

    /// (seq, batch id, random_id, operations)
    pub fn outbox_next(&self) -> Result<Option<(i64, Id, i64, Vec<Op>)>> {
        let r = self
            .0
            .lock()
            .query_row("SELECT seq,j,rid,ops FROM outbox WHERE sent = 0 ORDER BY seq LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?))
            })
            .optional()?;
        Ok(match r {
            Some((s, j, rid, ops)) => Some((s, j, rid, serde_json::from_str(&ops)?)),
            None => None,
        })
    }
    pub fn outbox_sent(&self, seq: i64) -> Result<()> {
        self.0.lock().execute("UPDATE outbox SET sent = 1 WHERE seq = ?1", [seq])?;
        Ok(())
    }
    pub fn outbox_len(&self) -> Result<i64> {
        Ok(self.0.lock().query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?)
    }

    /// Applies messages in channel order, then reapplies local operations not yet seen on the channel.
    /// Returns (changed, needs rebuild).
    pub fn apply_log(&self, entries: &[(i32, Entry)], cursor: i32) -> Result<(bool, bool)> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        let (mut changed, mut rejected) = (false, false);
        for (id, e) in entries {
            match e {
                Entry::Journal(j) => {
                    changed |= tx.execute("DELETE FROM outbox WHERE j = ?1", [&j.j])? == 0;
                    for op in &j.ops {
                        rejected |= apply(&tx, op)?;
                    }
                }
                Entry::File(m, wire) => {
                    let had: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM vols WHERE msg = ?1)", [id], |r| r.get(0))?;
                    changed |= !had;
                    apply_file(&tx, m, *id, *wire)?;
                }
            }
        }
        let pending: Vec<String> =
            tx.prepare("SELECT ops FROM outbox ORDER BY seq")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for p in pending {
            for op in serde_json::from_str::<Vec<Op>>(&p)? {
                apply(&tx, &op)?;
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta VALUES('cursor', ?1)", [cursor.to_string()])?;
        tx.commit()?;
        Ok((changed || rejected, rejected))
    }

    /// Clears what was projected from the channel; keeps the transfer queue, backup settings and unsent operations.
    pub fn reset_projection(&self) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        tx.execute_batch(
            "DELETE FROM nodes; DELETE FROM vols; DELETE FROM albums; DELETE FROM album_items; DELETE FROM previews;
             DELETE FROM fkeys; DELETE FROM shares;
             DELETE FROM meta WHERE k IN ('cursor','key','since_snap');",
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn export(&self) -> Result<Snapshot> {
        let c = self.0.lock();
        let mut nodes: Vec<SnapNode> = c
            .prepare("SELECT id,parent,cat,name,size,mtime,created,hash,enc,trashed,starred,vols FROM nodes ORDER BY id")?
            .query_map([], |r| {
                Ok(SnapNode {
                    i: r.get(0)?,
                    p: r.get(1)?,
                    f: r.get::<_, u8>(2)? == 0,
                    n: r.get(3)?,
                    s: r.get::<_, i64>(4)? as u64,
                    m: r.get(5)?,
                    c: r.get(6)?,
                    h: r.get(7)?,
                    e: r.get(8)?,
                    t: r.get(9)?,
                    x: r.get(10)?,
                    v: r.get(11)?,
                    l: vec![],
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut q = c.prepare("SELECT node,idx,msg,size FROM vols")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if let Ok(k) = nodes.binary_search_by(|n| n.i.as_str().cmp(&id)) {
                nodes[k].l.push((r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as u64));
            }
        }
        let albums = c
            .prepare("SELECT id,name,created FROM albums")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let items = c
            .prepare("SELECT album,node FROM album_items")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let previews = c
            .prepare("SELECT msg,enc,node,toff,tlen,poff,plen FROM previews")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, Prev(r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))))?
            .collect::<Result<_, _>>()?;
        let keys = c
            .prepare("SELECT node,key FROM fkeys")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let shares = shares(&c)?;
        Ok(Snapshot { nodes, albums, items, previews, keys, shares })
    }

    pub fn import(&self, s: &Snapshot) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        for n in &s.nodes {
            let cat = if n.f { Cat::Folder } else { Cat::of(&n.n) };
            tx.prepare_cached(
                "INSERT OR REPLACE INTO nodes(id,parent,cat,name,fold,size,mtime,created,hash,enc,trashed,starred,vols)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            )?
            .execute(params![n.i, n.p, cat as u8, n.n, fold(&n.n), n.s as i64, n.m, n.c, n.h, n.e, n.t, n.x, n.v])?;
            for (i, m, z) in &n.l {
                tx.execute("INSERT OR REPLACE INTO vols VALUES(?1,?2,?3,?4)", params![n.i, i, m, *z as i64])?;
            }
        }
        for a in &s.albums {
            tx.execute("INSERT OR REPLACE INTO albums VALUES(?1,?2,?3)", params![a.0, a.1, a.2])?;
        }
        for a in &s.items {
            tx.execute("INSERT OR IGNORE INTO album_items VALUES(?1,?2)", params![a.0, a.1])?;
        }
        for (msg, enc, p) in &s.previews {
            put_preview(&tx, *msg, *enc, p)?;
        }
        for (id, k) in &s.keys {
            tx.prepare_cached("INSERT OR IGNORE INTO fkeys VALUES(?1,?2)")?.execute([id, k])?;
        }
        for x in &s.shares {
            put_share(&tx, x)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn doomed(&self) -> Result<Vec<i32>> {
        let c = self.0.lock();
        Ok(c.prepare("SELECT msg FROM doomed LIMIT 100")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }
    pub fn doomed_done(&self, m: &[i32]) -> Result<()> {
        let c = self.0.lock();
        for m in m {
            c.execute("DELETE FROM doomed WHERE msg = ?1", [m])?;
        }
        Ok(())
    }

    // ---- queries ----

    pub fn item(&self, id: &str) -> Result<Option<Item>> {
        Ok(get(&self.0.lock(), id)?)
    }

    pub fn list(&self, v: &View, sort: SortBy, desc: bool) -> Result<Vec<Item>> {
        let c = self.0.lock();
        let run = |sql: String, p: &[&dyn rusqlite::ToSql]| -> Result<Vec<Item>> {
            Ok(c.prepare_cached(&sql)?.query_map(p, item)?.collect::<Result<_, _>>()?)
        };
        let live = format!("n.id NOT IN (SELECT id FROM dead) AND {WHOLE}");
        let mut out = match v {
            // Orphaned items (parent folder purged by another device) show up at the root instead of disappearing.
            View::Folder(id) if id.is_empty() => run(
                format!(
                    "SELECT {COLS} FROM nodes n WHERE n.trashed = 0 AND (n.parent = '' OR NOT EXISTS
                     (SELECT 1 FROM nodes p WHERE p.id = n.parent)) AND {WHOLE}"
                ),
                &[],
            )?,
            View::Folder(id) => run(format!("SELECT {COLS} FROM nodes n WHERE n.trashed = 0 AND n.parent = ?1 AND {WHOLE}"), &[id])?,
            View::Photos => run(format!("{DEAD} SELECT {COLS} FROM nodes n WHERE n.cat IN (1,2) AND {live}"), &[])?,
            View::Recent => run(
                format!("{DEAD} SELECT {COLS} FROM nodes n WHERE n.cat > 0 AND {live} ORDER BY n.created DESC LIMIT 200"),
                &[],
            )?,
            View::Starred => run(format!("{DEAD} SELECT {COLS} FROM nodes n WHERE n.starred = 1 AND {live}"), &[])?,
            View::Album(id) => run(
                format!("{DEAD} SELECT {COLS} FROM nodes n JOIN album_items a ON a.node = n.id WHERE a.album = ?1 AND {live}"),
                &[id],
            )?,
            View::Trash => run(format!("SELECT {COLS} FROM nodes n WHERE n.trashed > 0"), &[])?,
            View::Search(q) => {
                let words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
                let cond: String = (1..=words.len()).map(|i| format!(" AND instr(n.fold, ?{i}) > 0")).collect();
                let p: Vec<&dyn rusqlite::ToSql> = words.iter().map(|w| w as &dyn rusqlite::ToSql).collect();
                run(format!("{DEAD} SELECT {COLS} FROM nodes n WHERE {live}{cond}"), &p)?
            }
        };
        drop(c);
        match v {
            View::Photos => out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.id.cmp(&b.id))),
            View::Recent => {}
            View::Trash => out.sort_by_key(|i| std::cmp::Reverse(i.trashed)),
            _ => {
                let mut keyed: Vec<(String, Item)> = out.into_iter().map(|i| (fold(&i.name), i)).collect();
                keyed.sort_by(|(ka, a), (kb, b)| {
                    let name = || natural_cmp(ka, kb).then_with(|| a.id.cmp(&b.id));
                    let o = match sort {
                        SortBy::Name => name(),
                        SortBy::Date => a.created.cmp(&b.created).then_with(name),
                        SortBy::Modified => a.mtime.cmp(&b.mtime).then_with(name),
                        SortBy::Size => a.size.cmp(&b.size).then_with(name),
                        SortBy::Kind => (a.cat as u8, ext(&a.name)).cmp(&(b.cat as u8, ext(&b.name))).then_with(name),
                    };
                    b.is_folder().cmp(&a.is_folder()).then(if desc { o.reverse() } else { o })
                });
                out = keyed.into_iter().map(|k| k.1).collect();
            }
        }
        Ok(out)
    }

    /// Path from the root to `id`, including `id`.
    pub fn crumbs(&self, id: &str) -> Result<Vec<(Id, String)>> {
        let c = self.0.lock();
        let mut out = vec![];
        let mut cur = id.to_string();
        while !cur.is_empty() && out.len() < MAX_DEPTH {
            let Some(i) = get(&c, &cur)? else { break };
            out.push((cur, i.name));
            cur = i.parent;
        }
        out.reverse();
        Ok(out)
    }

    pub fn folder_ok(&self, id: &str) -> Result<bool> {
        Ok(id.is_empty() || self.item(id)?.is_some_and(|i| i.is_folder()))
    }

    /// (child, is folder), used to build the tree when downloading a whole folder.
    pub fn children(&self, id: &str) -> Result<Vec<Item>> {
        let c = self.0.lock();
        let sql = format!("SELECT {COLS} FROM nodes n WHERE n.parent = ?1 AND n.trashed = 0 AND {WHOLE}");
        Ok(c.prepare_cached(&sql)?.query_map([id], item)?.collect::<Result<_, _>>()?)
    }

    pub fn find_child(&self, parent: &str, name: &str, folder: bool) -> Result<Option<Id>> {
        Ok(self
            .0
            .lock()
            .query_row(
                "SELECT id FROM nodes WHERE parent = ?1 AND fold = ?2 AND lower(name) = lower(?3) AND trashed = 0
                 AND (cat = 0) = ?4 ORDER BY created DESC LIMIT 1",
                params![parent, fold(name), name, folder],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// "a.txt" → "a (2).txt" if the name is taken in the same folder.
    pub fn free_name(&self, parent: &str, name: &str) -> Result<String> {
        let (stem, e) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
            _ => (name, String::new()),
        };
        let mut out = name.to_string();
        let mut i = 2;
        while self.find_child(parent, &out, false)?.is_some() || self.find_child(parent, &out, true)?.is_some() {
            out = format!("{stem} ({i}){e}");
            i += 1;
        }
        Ok(out)
    }

    pub fn file(&self, id: &str) -> Result<Option<FileInfo>> {
        let c = self.0.lock();
        let Some(item) = get(&c, id)? else { return Ok(None) };
        let (hash, n): (String, u32) =
            c.query_row("SELECT hash, vols FROM nodes WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let vols: Vec<Vol> = c
            .prepare_cached("SELECT msg,size FROM vols WHERE node = ?1 ORDER BY idx")?
            .query_map([id], |r| Ok(Vol { msg: r.get(0)?, size: r.get::<_, i64>(1)? as u64 }))?
            .collect::<Result<_, _>>()?;
        Ok(Some(FileInfo { item, hash, complete: vols.len() == n as usize && n > 0, vols }))
    }

    pub fn hash_of(&self, id: &str) -> Result<String> {
        Ok(self.0.lock().query_row("SELECT hash FROM nodes WHERE id = ?1", [id], |r| r.get(0)).optional()?.unwrap_or_default())
    }

    pub fn add_file(&self, m: &FileMeta, vols: &[(i32, u64)]) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        for (i, (msg, size)) in vols.iter().enumerate() {
            apply_file(&tx, &FileMeta { i: i as u32, ..m.clone() }, *msg, *size)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn albums(&self) -> Result<Vec<Album>> {
        let c = self.0.lock();
        let mut v: Vec<Album> = c
            .prepare_cached(&format!(
                "{DEAD} SELECT a.id, a.name, (SELECT COUNT(*) FROM album_items i JOIN nodes n ON n.id = i.node
                 WHERE i.album = a.id AND n.id NOT IN (SELECT id FROM dead)) FROM albums a"
            ))?
            .query_map([], |r| Ok(Album { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))?
            .collect::<Result<_, _>>()?;
        v.sort_by(|a, b| natural_cmp(&fold(&a.name), &fold(&b.name)));
        Ok(v)
    }

    pub fn stats(&self) -> Result<Stats> {
        let c = self.0.lock();
        let mut s = Stats::default();
        let mut q = c.prepare_cached("SELECT cat, COUNT(*), SUM(size) FROM nodes WHERE cat > 0 GROUP BY cat")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let (cat, n, b): (u8, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            s.files += n as u64;
            s.bytes += b as u64;
            s.by_cat[Cat::from_u8(cat) as usize] += b as u64;
        }
        Ok(s)
    }

    // ---- transfers ----

    #[allow(clippy::too_many_arguments)]
    pub fn add_transfer(&self, up: bool, node: &str, path: &str, parent: &str, name: &str, size: u64, replace: bool) -> Result<bool> {
        let c = self.0.lock();
        // Adding a failed job again counts as a retry.
        c.execute(
            "UPDATE transfers SET state = 0, error = '' WHERE up = ?1 AND path = ?2 AND parent = ?3 AND state = 4",
            params![up, path, parent],
        )?;
        Ok(c.execute(
            "INSERT INTO transfers(up,node,path,parent,name,size,replace) SELECT ?1,?2,?3,?4,?5,?6,?7
             WHERE NOT EXISTS(SELECT 1 FROM transfers WHERE up = ?1 AND path = ?3 AND parent = ?4 AND state <> 3)",
            params![up, node, path, parent, name, size as i64, replace],
        )? > 0)
    }
    /// Takes the next job and marks it as running.
    pub fn next_transfer(&self) -> Result<Option<TRow>> {
        let c = self.0.lock();
        let r = c
            .query_row(
                // Two files with the same name in one folder go one after the other, so the second one gets a free name.
                "SELECT id,up,node,path,parent,name,size,mtime,hash,enc,replace FROM transfers t WHERE state = 0
                 AND NOT EXISTS(SELECT 1 FROM transfers r WHERE r.state = 1 AND r.up = 1 AND t.up = 1
                   AND r.parent = t.parent AND lower(r.name) = lower(t.name))
                 ORDER BY id LIMIT 1",
                [],
                |r| {
                    Ok(TRow {
                        id: r.get(0)?,
                        up: r.get(1)?,
                        node: r.get(2)?,
                        path: r.get(3)?,
                        parent: r.get(4)?,
                        name: r.get(5)?,
                        size: r.get::<_, i64>(6)? as u64,
                        mtime: r.get(7)?,
                        hash: r.get(8)?,
                        enc: r.get(9)?,
                        replace: r.get(10)?,
                    })
                },
            )
            .optional()?;
        if let Some(t) = &r {
            c.execute("UPDATE transfers SET state = 1, error = '' WHERE id = ?1", [t.id])?;
        }
        Ok(r)
    }
    /// Is anything being uploaded or about to be?
    pub fn uploading(&self) -> Result<bool> {
        Ok(self.0.lock().query_row("SELECT EXISTS(SELECT 1 FROM transfers WHERE up = 1 AND state IN (0, 1))", [], |r| r.get(0))?)
    }
    pub fn save_transfer(&self, t: &TRow) -> Result<()> {
        self.0.lock().execute(
            "UPDATE transfers SET node=?2, name=?3, size=?4, mtime=?5, hash=?6, enc=?7 WHERE id = ?1",
            params![t.id, t.node, t.name, t.size as i64, t.mtime, t.hash, t.enc],
        )?;
        Ok(())
    }
    /// Only changes if the current state is in `from`, so a late result cannot override a user command.
    pub fn set_tstate(&self, id: Option<i64>, from: &[TState], to: TState, err: &str) -> Result<usize> {
        let from: Vec<String> = from.iter().map(|s| (*s as u8).to_string()).collect();
        Ok(self.0.lock().execute(
            &format!("UPDATE transfers SET state = ?2, error = ?3, at = ?4 WHERE (?1 IS NULL OR id = ?1) AND state IN ({})", from.join(",")),
            params![id, to as u8, err, now()],
        )?)
    }
    pub fn set_tdone(&self, id: i64, done: u64) -> Result<()> {
        self.0.lock().execute("UPDATE transfers SET done = ?2 WHERE id = ?1", params![id, done as i64])?;
        Ok(())
    }
    pub fn drop_transfer(&self, id: i64) -> Result<Option<(bool, String)>> {
        let c = self.0.lock();
        // Parts already sent for an unfinished file would become garbage on the channel if not deleted.
        c.execute(
            "INSERT OR IGNORE INTO doomed SELECT p.msg FROM tparts p JOIN transfers t ON t.id = p.transfer
             WHERE t.id = ?1 AND t.up = 1 AND t.state <> 3 AND p.msg > 0",
            [id],
        )?;
        let r = c
            .query_row("SELECT up, path FROM transfers WHERE id = ?1 AND state <> 3", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        c.execute("DELETE FROM tparts WHERE transfer = ?1", [id])?;
        c.execute("DELETE FROM transfers WHERE id = ?1", [id])?;
        Ok(r)
    }
    pub fn clear_done(&self) -> Result<()> {
        self.0.lock().execute_batch(
            "DELETE FROM tparts WHERE transfer IN (SELECT id FROM transfers WHERE state = 3); DELETE FROM transfers WHERE state = 3;",
        )?;
        Ok(())
    }
    pub fn transfers(&self) -> Result<TransferList> {
        let c = self.0.lock();
        let mut l = TransferList::default();
        let mut q = c.prepare_cached("SELECT state, COUNT(*) FROM transfers GROUP BY state")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let n = r.get(1)?;
            match TState::from_u8(r.get(0)?) {
                TState::Queued => l.queued = n,
                TState::Running => l.active = n,
                TState::Paused => l.paused = n,
                TState::Done => l.done = n,
                TState::Failed => l.failed = n,
            }
        }
        l.rows = c
            .prepare_cached(
                "SELECT id,up,name,size,done,state,error,at FROM transfers
                 ORDER BY CASE state WHEN 1 THEN 0 WHEN 4 THEN 1 WHEN 2 THEN 2 WHEN 0 THEN 3 ELSE 4 END,
                 CASE state WHEN 3 THEN -at ELSE 0 END, CASE state WHEN 3 THEN -id ELSE id END LIMIT 100",
            )?
            .query_map([], |r| {
                Ok(Transfer {
                    id: r.get(0)?,
                    up: r.get(1)?,
                    name: r.get(2)?,
                    size: r.get::<_, i64>(3)? as u64,
                    done: r.get::<_, i64>(4)? as u64,
                    speed: 0,
                    state: TState::from_u8(r.get(5)?),
                    error: r.get(6)?,
                    at: r.get(7)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(l)
    }

    pub fn tpart(&self, t: i64, vol: u32) -> Result<Option<TPart>> {
        Ok(self
            .0
            .lock()
            .query_row("SELECT file_id,rid,bits,msg FROM tparts WHERE transfer = ?1 AND vol = ?2", params![t, vol], |r| {
                Ok(TPart { file_id: r.get(0)?, rid: r.get(1)?, bits: r.get(2)?, msg: r.get(3)? })
            })
            .optional()?)
    }
    pub fn save_tpart(&self, t: i64, vol: u32, p: &TPart) -> Result<()> {
        // If the transfer was just canceled, its parts must not be recorded again.
        self.0.lock().execute(
            "INSERT OR REPLACE INTO tparts SELECT ?1,?2,?3,?4,?5,?6 WHERE EXISTS(SELECT 1 FROM transfers WHERE id = ?1)",
            params![t, vol, p.file_id, p.rid, p.bits, p.msg],
        )?;
        Ok(())
    }
    pub fn clear_tparts(&self, t: i64) -> Result<()> {
        let c = self.0.lock();
        c.execute("INSERT OR IGNORE INTO doomed SELECT msg FROM tparts WHERE transfer = ?1 AND msg > 0", [t])?;
        c.execute("DELETE FROM tparts WHERE transfer = ?1", [t])?;
        Ok(())
    }

    // ---- small copies ----

    pub fn preview(&self, id: &str) -> Result<Option<(i32, bool, Prev)>> {
        Ok(self.previews("node = ?1", &id)?.pop())
    }
    /// Everything in one pack.
    pub fn pack(&self, msg: i32) -> Result<Vec<(i32, bool, Prev)>> {
        self.previews("msg = ?1", &msg)
    }
    fn previews(&self, cond: &str, p: &dyn rusqlite::ToSql) -> Result<Vec<(i32, bool, Prev)>> {
        let c = self.0.lock();
        Ok(c.prepare_cached(&format!("SELECT msg,enc,node,toff,tlen,poff,plen FROM previews WHERE {cond}"))?
            .query_map([p], |r| Ok((r.get(0)?, r.get(1)?, Prev(r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))))?
            .collect::<Result<_, _>>()?)
    }
    /// Remembers the file on this device that `id` was uploaded from.
    pub fn set_source(&self, id: &str, path: &str, size: u64, mtime: i64) -> Result<()> {
        self.0.lock().execute("INSERT OR REPLACE INTO sources VALUES(?1,?2,?3,?4)", params![id, path, size as i64, mtime])?;
        Ok(())
    }
    /// (path, size, modification time) at the time of the upload.
    pub fn source(&self, id: &str) -> Result<Option<(String, u64, i64)>> {
        let c = self.0.lock();
        let r = c.query_row("SELECT path,size,mtime FROM sources WHERE node = ?1", [id], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?))
        });
        Ok(r.optional()?)
    }
    /// Queues a file for the next pack, unless it already has small copies.
    pub fn want_preview(&self, id: &str) -> Result<()> {
        self.0.lock().execute(
            "INSERT OR IGNORE INTO prev_todo SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM previews WHERE node = ?1)",
            [id],
        )?;
        Ok(())
    }
    pub fn preview_todo(&self, max: usize) -> Result<Vec<Id>> {
        let c = self.0.lock();
        Ok(c.prepare_cached(
            &format!("SELECT t.node FROM prev_todo t JOIN nodes n ON n.id = t.node WHERE {READY} ORDER BY n.created, n.name, t.node LIMIT ?1"),
        )?
        .query_map([max as i64], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
    }
    pub fn preview_left(&self) -> Result<u32> {
        Ok(self.0.lock().query_row(
            &format!("SELECT COUNT(*) FROM prev_todo t JOIN nodes n ON n.id = t.node WHERE {READY}"),
            [],
            |r| r.get(0),
        )?)
    }
    pub fn preview_done(&self, ids: &[Id]) -> Result<()> {
        let c = self.0.lock();
        for id in ids {
            c.prepare_cached("DELETE FROM prev_todo WHERE node = ?1")?.execute([id])?;
        }
        Ok(())
    }

    // ---- backup ----

    pub fn backups(&self) -> Result<Vec<Backup>> {
        let c = self.0.lock();
        Ok(c.prepare("SELECT id,path,folder,last FROM backups ORDER BY id")?
            .query_map([], |r| Ok(Backup { id: r.get(0)?, path: r.get(1)?, folder: r.get(2)?, last: r.get(3)? }))?
            .collect::<Result<_, _>>()?)
    }
    pub fn add_backup(&self, path: &str, folder: &str) -> Result<()> {
        self.0.lock().execute("INSERT OR IGNORE INTO backups(path,folder) VALUES(?1,?2)", [path, folder])?;
        Ok(())
    }
    pub fn del_backup(&self, id: i64) -> Result<()> {
        let c = self.0.lock();
        c.execute("DELETE FROM backups WHERE id = ?1", [id])?;
        c.execute("DELETE FROM backup_files WHERE backup = ?1", [id])?;
        Ok(())
    }
    pub fn backup_scanned(&self, id: i64) -> Result<()> {
        self.0.lock().execute("UPDATE backups SET last = ?2 WHERE id = ?1", params![id, now()])?;
        Ok(())
    }
    /// `true` if the file is new or changed since the last scan.
    pub fn backup_changed(&self, id: i64, path: &str, size: u64, mtime: i64) -> Result<bool> {
        let same: bool = self.0.lock().query_row(
            "SELECT EXISTS(SELECT 1 FROM backup_files WHERE backup=?1 AND path=?2 AND size=?3 AND mtime=?4)",
            params![id, path, size as i64, mtime],
            |r| r.get(0),
        )?;
        Ok(!same)
    }
    pub fn backup_mark(&self, id: i64, path: &str, size: u64, mtime: i64) -> Result<()> {
        self.0.lock().execute("INSERT OR REPLACE INTO backup_files VALUES(?1,?2,?3,?4)", params![id, path, size as i64, mtime])?;
        Ok(())
    }
}

/// Shares, and what this device still has to post for them.
impl Store {
    pub fn file_key(&self, id: &str) -> Result<Option<String>> {
        let c = self.0.lock();
        let r = c.prepare_cached("SELECT key FROM fkeys WHERE node = ?1")?.query_row([id], |r| r.get(0)).optional()?;
        Ok(r)
    }
    pub fn shares(&self) -> Result<Vec<Share>> {
        shares(&self.0.lock())
    }
    pub fn share(&self, id: &str) -> Result<Option<Share>> {
        Ok(self.shares()?.into_iter().find(|s| s.id == id))
    }
    /// Remembers what goes into a share. Folders are done from the start.
    pub fn share_begin(&self, id: &str, items: &[Item]) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        for (i, it) in items.iter().enumerate() {
            tx.prepare_cached("INSERT OR REPLACE INTO share_items VALUES(?1,?2,?3,?4,?5)")?.execute(params![
                id,
                i as i64,
                it.id,
                it.size as i64,
                if it.is_folder() { 3 } else { 0 }
            ])?;
        }
        tx.commit()?;
        Ok(())
    }
    /// (number, file, state): 0 to do, 1 posted, 2 left out, 3 folder.
    pub fn share_items(&self, id: &str) -> Result<Vec<(u32, Id, u8)>> {
        let c = self.0.lock();
        let v = c
            .prepare_cached("SELECT seq,node,state FROM share_items WHERE share = ?1 ORDER BY seq")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }
    pub fn share_mark(&self, id: &str, seqs: &[u32], state: u8) -> Result<()> {
        let mut c = self.0.lock();
        let tx = c.transaction()?;
        for s in seqs {
            tx.prepare_cached("UPDATE share_items SET state = ?3 WHERE share = ?1 AND seq = ?2")?.execute(params![id, s, state])?;
        }
        tx.commit()?;
        Ok(())
    }
    /// (files finished, files, bytes finished, bytes, files left out)
    pub fn share_progress(&self, id: &str) -> Result<(u32, u32, u64, u64, u32)> {
        Ok(self.0.lock().query_row(
            "SELECT COALESCE(SUM(state > 0),0), COUNT(*), COALESCE(SUM(size * (state > 0)),0), COALESCE(SUM(size),0),
             COALESCE(SUM(state = 2),0) FROM share_items WHERE share = ?1 AND state < 3",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64, r.get::<_, i64>(3)? as u64, r.get(4)?)),
        )?)
    }
    /// The work list is not needed once everything is posted.
    pub fn share_finish(&self, id: &str) -> Result<()> {
        let c = self.0.lock();
        c.execute("DELETE FROM share_items WHERE share = ?1", [id])?;
        c.execute("DELETE FROM share_errors WHERE share = ?1", [id])?;
        Ok(())
    }
    /// An empty text clears it.
    pub fn share_failed(&self, id: &str, error: &str) -> Result<()> {
        let c = self.0.lock();
        if error.is_empty() {
            c.execute("DELETE FROM share_errors WHERE share = ?1", [id])?;
        } else {
            c.execute("INSERT OR REPLACE INTO share_errors VALUES(?1,?2)", [id, error])?;
        }
        Ok(())
    }
    pub fn share_error(&self, id: &str) -> Result<String> {
        let c = self.0.lock();
        Ok(c.query_row("SELECT error FROM share_errors WHERE share = ?1", [id], |r| r.get(0)).optional()?.unwrap_or_default())
    }
}

impl Store {
    pub fn folders(&self) -> Result<Vec<Item>> {
        let c = self.0.lock();
        let sql = format!("{DEAD} SELECT {COLS} FROM nodes n WHERE n.cat = 0 AND n.id NOT IN (SELECT id FROM dead)");
        let mut v: Vec<Item> = c.prepare_cached(&sql)?.query_map([], item)?.collect::<Result<_, _>>()?;
        v.sort_by(|a, b| natural_cmp(&fold(&a.name), &fold(&b.name)));
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_without_transfer_times_is_upgraded() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("old.db");
        let c = Connection::open(&p).unwrap();
        c.execute_batch(&SCHEMA.replace(", at INTEGER NOT NULL DEFAULT 0", "")).unwrap();
        c.execute("INSERT INTO transfers(up,node,path,name,state) VALUES(1,'n','p','old.txt',3)", []).unwrap();
        assert!(c.prepare("SELECT at FROM transfers").is_err());
        drop(c);
        for _ in 0..2 {
            let s = Store::open(&p).unwrap();
            let l = s.transfers().unwrap();
            assert_eq!((l.rows[0].name.as_str(), l.rows[0].at), ("old.txt", 0));
        }
    }
}
