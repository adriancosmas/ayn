//! Local-first record store (SQLite).
//!
//! Every local write is stamped with the device clock and marked `dirty` until
//! the server confirms it. Remote records are applied by HLC, so a local edit
//! that is newer than the server copy survives a pull and is pushed next sync.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use ayn_core::sync::should_apply;
use ayn_core::{Clock, Hlc, Item, Kind, Record};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records (
    id      TEXT PRIMARY KEY,
    kind    TEXT NOT NULL,
    hlc     TEXT NOT NULL,
    deleted INTEGER NOT NULL,
    item    TEXT NOT NULL,
    dirty   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS records_kind ON records (kind, deleted);
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

struct Inner {
    conn: Connection,
    clock: Clock,
    path: PathBuf,
}

const DB_FILE: &str = "ayn.db";

/// Where data lives unless the user picked a folder.
fn default_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| ".".into()).join("ayn")
}

/// Holds the folder the user picked. It stays in the default folder because
/// the database cannot say where the database is.
fn pointer_file() -> PathBuf {
    default_dir().join("data-dir")
}

/// Folder holding the database and the pictures of notes.
pub fn data_dir() -> PathBuf {
    db_path().parent().map(Path::to_owned).unwrap_or_default()
}

/// A picture path as stored in a note: relative to the data folder, or absolute.
pub fn image_path(stored: &str) -> PathBuf {
    let p = Path::new(stored);
    if p.is_absolute() { p.to_owned() } else { data_dir().join(p) }
}

/// Save picture bytes (a pasted image) into `<data folder>/images` and return its stored path.
pub fn import_image_bytes(ext: &str, bytes: &[u8]) -> Result<String> {
    let name = format!("{}.{ext}", Uuid::now_v7());
    let dir = data_dir().join("images");
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    std::fs::write(dir.join(&name), bytes).context("save the pasted image")?;
    Ok(format!("images/{name}"))
}

/// Copy a picture into `<data folder>/images` and return its stored path.
pub fn import_image(src: &Path) -> Result<String> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    anyhow::ensure!(
        ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ext.as_str()),
        "not a picture file: {}",
        src.display()
    );
    let name = format!("{}.{ext}", Uuid::now_v7());
    let dir = data_dir().join("images");
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    std::fs::copy(src, dir.join(&name)).with_context(|| format!("copy {}", src.display()))?;
    Ok(format!("images/{name}"))
}

/// The database file: `AYN_DB`, else the folder picked in Settings, else the default.
pub fn db_path() -> PathBuf {
    if let Ok(p) = std::env::var("AYN_DB") {
        return p.into();
    }
    match std::fs::read_to_string(pointer_file()) {
        Ok(dir) if !dir.trim().is_empty() => Path::new(dir.trim()).join(DB_FILE),
        _ => default_dir().join(DB_FILE),
    }
}

#[derive(Clone)]
pub struct Store(Arc<Mutex<Inner>>);

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;

        let clock = match get_meta(&conn, "clock")? {
            Some(s) => Clock::resume(s.parse()?),
            None => {
                // Random node id so two devices never tie on the same stamp.
                let node = Uuid::new_v4().as_u64_pair().0;
                let clock = Clock::new(node);
                set_meta(&conn, "clock", &clock.last().to_string())?;
                clock
            }
        };
        Ok(Self(Arc::new(Mutex::new(Inner { conn, clock, path: path.to_owned() }))))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().expect("store mutex poisoned")
    }

    /// Folder holding the database in use.
    pub fn dir(&self) -> PathBuf {
        let path = self.lock().path.clone();
        path.parent().map(Path::to_owned).unwrap_or_default()
    }

    /// Make `dir` the data folder from the next launch. A database already
    /// there is used as it is; otherwise a consistent copy of this one is made.
    /// Returns whether an existing database was adopted.
    pub fn move_to(&self, dir: &Path) -> Result<bool> {
        let target = dir.join(DB_FILE);
        let adopted = target.exists();
        if !adopted {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
            let inner = self.lock();
            // Pictures of notes live beside the database.
            let images = inner.path.parent().map(Path::to_owned).unwrap_or_default().join("images");
            if images.is_dir() {
                std::fs::create_dir_all(dir.join("images"))?;
                for entry in std::fs::read_dir(&images)?.flatten() {
                    std::fs::copy(entry.path(), dir.join("images").join(entry.file_name()))?;
                }
            }
            inner
                .conn
                .execute("VACUUM INTO ?1", [target.to_string_lossy().as_ref()])
                .with_context(|| format!("copy data to {}", target.display()))?;
        }
        let pointer = pointer_file();
        if let Some(parent) = pointer.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&pointer, dir.to_string_lossy().as_bytes()).context("remember the data folder")?;
        Ok(adopted)
    }

    /// Live (not deleted) records of one kind, newest edit first.
    pub fn list(&self, kind: Kind) -> Result<Vec<Record>> {
        let inner = self.lock();
        let mut stmt = inner.conn.prepare(
            "SELECT id, hlc, deleted, item FROM records
             WHERE kind = ?1 AND deleted = 0 ORDER BY hlc DESC",
        )?;
        let rows = stmt.query_map([kind.as_str()], row_to_parts)?;
        rows.map(|r| parts_to_record(r?)).collect()
    }

    /// Every tag on a live record, unique, in first-seen order.
    pub fn all_tags(&self) -> Result<Vec<String>> {
        let inner = self.lock();
        let mut stmt = inner.conn.prepare("SELECT item FROM records WHERE deleted = 0")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<String> = Vec::new();
        for row in rows {
            let item: Item = serde_json::from_str(&row?)?;
            let tags = match &item {
                Item::Note(n) => &n.tags,
                Item::Bookmark(b) => &b.tags,
                Item::Snippet(s) => &s.tags,
                Item::Prompt(p) => &p.tags,
            };
            for t in tags {
                if !out.contains(t) {
                    out.push(t.clone());
                }
            }
        }
        Ok(out)
    }

    pub fn get(&self, id: Uuid) -> Result<Option<Record>> {
        let inner = self.lock();
        let parts = inner
            .conn
            .query_row(
                "SELECT id, hlc, deleted, item FROM records WHERE id = ?1",
                [id.to_string()],
                row_to_parts,
            )
            .optional()?;
        parts.map(parts_to_record).transpose()
    }

    /// Create (`id: None`) or overwrite a record with a fresh stamp.
    pub fn save(&self, id: Option<Uuid>, item: Item) -> Result<Record> {
        let mut inner = self.lock();
        let rec = Record {
            id: id.unwrap_or_else(Uuid::now_v7),
            hlc: inner.clock.tick(now_ms()),
            deleted: false,
            item,
        };
        write(&inner.conn, &rec, true)?;
        set_meta(&inner.conn, "clock", &inner.clock.last().to_string())?;
        Ok(rec)
    }

    /// Soft delete: keeps a tombstone so the deletion syncs.
    pub fn delete(&self, id: Uuid) -> Result<()> {
        let Some(mut rec) = self.get(id)? else { return Ok(()) };
        let mut inner = self.lock();
        rec.hlc = inner.clock.tick(now_ms());
        rec.deleted = true;
        write(&inner.conn, &rec, true)?;
        set_meta(&inner.conn, "clock", &inner.clock.last().to_string())?;
        Ok(())
    }

    pub fn dirty(&self) -> Result<Vec<Record>> {
        let inner = self.lock();
        let mut stmt =
            inner.conn.prepare("SELECT id, hlc, deleted, item FROM records WHERE dirty = 1")?;
        let rows = stmt.query_map([], row_to_parts)?;
        rows.map(|r| parts_to_record(r?)).collect()
    }

    /// Clear `dirty` only where the stamp is unchanged, so an edit made while
    /// a push was in flight still gets pushed next time.
    pub fn mark_clean(&self, pushed: &[(Uuid, Hlc)]) -> Result<()> {
        let mut inner = self.lock();
        let tx = inner.conn.transaction()?;
        for (id, hlc) in pushed {
            tx.execute(
                "UPDATE records SET dirty = 0 WHERE id = ?1 AND hlc = ?2",
                params![id.to_string(), hlc.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Apply records from the server. Returns how many changed local state.
    pub fn apply_remote(&self, records: &[Record]) -> Result<usize> {
        let mut inner = self.lock();
        let wall = now_ms();
        let mut changed = 0;
        let Inner { conn, clock, .. } = &mut *inner;
        let tx = conn.transaction()?;
        for rec in records {
            clock.observe(rec.hlc, wall);
            let existing: Option<String> = tx
                .query_row("SELECT hlc FROM records WHERE id = ?1", [rec.id.to_string()], |r| {
                    r.get(0)
                })
                .optional()?;
            let existing = existing.map(|s| s.parse::<Hlc>()).transpose()?;
            if should_apply(existing, rec.hlc) {
                write(&tx, rec, false)?;
                changed += 1;
            }
        }
        set_meta(&tx, "clock", &clock.last().to_string())?;
        tx.commit()?;
        Ok(changed)
    }

    /// Device-local UI preference (theme, sidebar). Not synced.
    pub fn pref(&self, key: &str) -> Option<String> {
        get_meta(&self.lock().conn, &format!("pref.{key}")).ok().flatten()
    }

    pub fn set_pref(&self, key: &str, value: &str) {
        // A lost preference is harmless; never fail the UI over it.
        let _ = set_meta(&self.lock().conn, &format!("pref.{key}"), value);
    }

    pub fn cursor(&self) -> Result<u64> {
        Ok(get_meta(&self.lock().conn, "cursor")?.map(|s| s.parse()).transpose()?.unwrap_or(0))
    }

    pub fn set_cursor(&self, cursor: u64) -> Result<()> {
        set_meta(&self.lock().conn, "cursor", &cursor.to_string())
    }
}

type Parts = (String, String, bool, String);

fn row_to_parts(r: &rusqlite::Row<'_>) -> rusqlite::Result<Parts> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}

fn parts_to_record((id, hlc, deleted, item): Parts) -> Result<Record> {
    Ok(Record { id: id.parse()?, hlc: hlc.parse()?, deleted, item: serde_json::from_str(&item)? })
}

fn write(conn: &Connection, rec: &Record, dirty: bool) -> Result<()> {
    conn.execute(
        "INSERT INTO records (id, kind, hlc, deleted, item, dirty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
            kind = excluded.kind, hlc = excluded.hlc, deleted = excluded.deleted,
            item = excluded.item, dirty = excluded.dirty",
        params![
            rec.id.to_string(),
            rec.kind().as_str(),
            rec.hlc.to_string(),
            rec.deleted,
            serde_json::to_string(&rec.item)?,
            dirty
        ],
    )?;
    Ok(())
}

fn get_meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ayn_core::Note;

    fn note(title: &str) -> Item {
        Item::Note(Note { title: title.into(), ..Default::default() })
    }

    fn open() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("a.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn copy_keeps_records() {
        let (_dir, store) = open();
        let rec = store.save(None, note("kept")).unwrap();
        let target = tempfile::tempdir().unwrap();
        let copy = target.path().join(DB_FILE);
        store.lock().conn.execute("VACUUM INTO ?1", [copy.to_string_lossy().as_ref()]).unwrap();
        assert_eq!(Store::open(&copy).unwrap().get(rec.id).unwrap().unwrap().item, rec.item);
        assert_eq!(store.dir(), _dir.path());
    }

    #[test]
    fn save_list_delete() {
        let (_d, s) = open();
        let a = s.save(None, note("a")).unwrap();
        let b = s.save(None, note("b")).unwrap();
        let titles: Vec<_> =
            s.list(Kind::Note).unwrap().iter().map(|r| r.item.title().to_owned()).collect();
        assert_eq!(titles, ["b", "a"]);

        s.delete(a.id).unwrap();
        assert_eq!(s.list(Kind::Note).unwrap().len(), 1);
        assert!(s.get(a.id).unwrap().unwrap().deleted);
        assert_eq!(s.dirty().unwrap().len(), 2);
        assert!(s.list(Kind::Bookmark).unwrap().is_empty());
        let _ = b;
    }

    #[test]
    fn clock_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let first = Store::open(&path).unwrap().save(None, note("x")).unwrap();
        let second = Store::open(&path).unwrap().save(None, note("y")).unwrap();
        assert!(second.hlc > first.hlc);
        assert_eq!(first.hlc.node, second.hlc.node);
    }

    #[test]
    fn edit_during_push_stays_dirty() {
        let (_d, s) = open();
        let r1 = s.save(None, note("v1")).unwrap();
        let pushed = vec![(r1.id, r1.hlc)];
        s.save(Some(r1.id), note("v2")).unwrap(); // edit lands mid-push
        s.mark_clean(&pushed).unwrap();
        assert_eq!(s.dirty().unwrap().len(), 1);
    }

    #[test]
    fn remote_apply_respects_newer_local_edit() {
        let (_d, s) = open();
        let local = s.save(None, note("local")).unwrap();
        let older = Record { hlc: Hlc { ms: 1, counter: 0, node: 9 }, ..local.clone() };
        assert_eq!(s.apply_remote(&[older]).unwrap(), 0);
        assert_eq!(s.get(local.id).unwrap().unwrap().item.title(), "local");

        let newer = Record {
            hlc: Hlc { ms: local.hlc.ms + 1000, counter: 0, node: 9 },
            item: note("remote"),
            ..local.clone()
        };
        assert_eq!(s.apply_remote(std::slice::from_ref(&newer)).unwrap(), 1);
        assert_eq!(s.get(local.id).unwrap().unwrap().item.title(), "remote");
        assert!(s.dirty().unwrap().is_empty());
        // Next local write sorts after what we observed.
        assert!(s.save(Some(local.id), note("again")).unwrap().hlc > newer.hlc);
    }
}
