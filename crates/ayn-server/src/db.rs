//! Server-side record store. SQLite, one connection behind a mutex: writes are
//! serialized, which keeps `seq` assignment strictly ordered with commits.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use ayn_core::sync::{PullResponse, should_apply};
use ayn_core::{Hlc, Item, Record};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records (
    id      TEXT PRIMARY KEY,
    kind    TEXT NOT NULL,
    hlc     TEXT NOT NULL,
    deleted INTEGER NOT NULL,
    item    TEXT NOT NULL,
    seq     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS records_seq ON records (seq);
";

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path.as_ref())
            .with_context(|| format!("open {}", path.as_ref().display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Store each record that is newer than the server copy. Returns the ids
    /// that were stored.
    pub fn push(&self, records: &[Record]) -> Result<Vec<Uuid>> {
        let mut conn = self.0.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        let mut seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM records", [], |r| r.get(0))?;
        let mut accepted = Vec::new();
        for rec in records {
            let id = rec.id.to_string();
            let existing: Option<String> = tx
                .query_row("SELECT hlc FROM records WHERE id = ?1", [&id], |r| r.get(0))
                .optional()?;
            let existing = existing.map(|s| s.parse::<Hlc>()).transpose()?;
            if !should_apply(existing, rec.hlc) {
                continue;
            }
            seq += 1;
            tx.execute(
                "INSERT INTO records (id, kind, hlc, deleted, item, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE SET
                    kind = excluded.kind, hlc = excluded.hlc, deleted = excluded.deleted,
                    item = excluded.item, seq = excluded.seq",
                params![
                    id,
                    rec.kind().as_str(),
                    rec.hlc.to_string(),
                    rec.deleted,
                    serde_json::to_string(&rec.item)?,
                    seq
                ],
            )?;
            accepted.push(rec.id);
        }
        tx.commit()?;
        Ok(accepted)
    }

    pub fn pull(&self, since: u64, limit: u32) -> Result<PullResponse> {
        let conn = self.0.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, hlc, deleted, item, seq FROM records WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since as i64, limit as i64 + 1], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;

        let mut records = Vec::new();
        let mut cursor = since;
        let mut more = false;
        for row in rows {
            let (id, hlc, deleted, item, seq) = row?;
            if records.len() == limit as usize {
                more = true;
                break;
            }
            records.push(Record {
                id: id.parse()?,
                hlc: hlc.parse()?,
                deleted,
                item: serde_json::from_str::<Item>(&item)?,
            });
            cursor = seq as u64;
        }
        Ok(PullResponse { records, cursor, more })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ayn_core::Note;

    fn rec(id: Uuid, ms: u64, title: &str) -> Record {
        Record {
            id,
            hlc: Hlc { ms, counter: 0, node: 1 },
            deleted: false,
            item: Item::Note(Note { title: title.into(), ..Default::default() }),
        }
    }

    #[test]
    fn push_pull_and_last_writer_wins() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("t.db")).unwrap();
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());

        assert_eq!(db.push(&[rec(a, 10, "a1"), rec(b, 10, "b1")]).unwrap(), vec![a, b]);
        // Older write for `a` is rejected; newer write for `b` is stored.
        assert_eq!(db.push(&[rec(a, 5, "stale"), rec(b, 20, "b2")]).unwrap(), vec![b]);

        let all = db.pull(0, 100).unwrap();
        assert_eq!(all.records.len(), 2);
        assert!(!all.more);
        assert_eq!(all.records[0].item.title(), "a1");
        assert_eq!(all.records[1].item.title(), "b2");

        // Only the record changed after the cursor comes back.
        db.push(&[rec(a, 30, "a2")]).unwrap();
        let next = db.pull(all.cursor, 100).unwrap();
        assert_eq!(next.records.len(), 1);
        assert_eq!(next.records[0].item.title(), "a2");
    }

    #[test]
    fn pull_pages() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("t.db")).unwrap();
        let recs: Vec<_> = (0..5).map(|i| rec(Uuid::now_v7(), 1, &i.to_string())).collect();
        db.push(&recs).unwrap();

        let p1 = db.pull(0, 2).unwrap();
        assert_eq!((p1.records.len(), p1.more), (2, true));
        let p2 = db.pull(p1.cursor, 2).unwrap();
        let p3 = db.pull(p2.cursor, 2).unwrap();
        assert_eq!((p3.records.len(), p3.more), (1, false));
    }
}
