//! The database: the driver of a spec. (CORE-001)
//!
//! One SQLite file in WAL mode, so the viewer reads while a CLI command or
//! the MCP server writes. Two tables: `items`, the current state of every
//! requirement, decision, milestone, document and area as JSON; and
//! `revisions`, every change ever made to them, with who made it, what it
//! was before and what it became. An item's version is the number of
//! revisions it has had.
//!
//! Items are only changed by `put`, inside a transaction, so there is never
//! an item without the revision that made it. (VER-001)

use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::time;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS items (
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    data TEXT NOT NULL,
    version INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
);
CREATE TABLE IF NOT EXISTS revisions (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    op TEXT NOT NULL,
    before TEXT,
    after TEXT,
    message TEXT NOT NULL DEFAULT '',
    batch TEXT NOT NULL DEFAULT '',
    journaled INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS revisions_key ON revisions(kind, key, seq);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

/// One change to one item, as stored and as journaled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    /// Time-ordered and unique across machines: `<ms>-<random>`.
    pub id: String,
    pub at: i64,
    /// cli, mcp or tui.
    pub actor: String,
    pub kind: String,
    pub key: String,
    /// create, update or delete.
    pub op: String,
    #[serde(default)]
    pub before: Value,
    #[serde(default)]
    pub after: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// The revisions one command made share a batch.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub batch: String,
}

impl Revision {
    pub fn summary(&self) -> Value {
        serde_json::json!({
            "revision": self.id, "time": time::rfc3339(self.at), "actor": self.actor,
            "kind": self.kind, "key": self.key, "op": self.op, "message": self.message,
        })
    }
}

pub struct Store {
    db: Connection,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A short random tag for revision and batch IDs. Not secret, only unlikely
/// to repeat on two machines in the same millisecond.
pub fn random_tag() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    format!("{:08x}", hasher.finish() as u32)
}

pub fn new_revision_id(at: i64) -> String {
    format!("{at:013}-{}", random_tag())
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let db = Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        db.busy_timeout(Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Store { db })
    }

    pub fn in_memory() -> Result<Store> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA)?;
        Ok(Store { db })
    }

    /// Start a write transaction, taking the write lock now so two writers
    /// never interleave their revisions.
    pub fn begin(&self) -> Result<()> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        Ok(())
    }

    pub fn commit(&self) -> Result<()> {
        self.db.execute_batch("COMMIT")?;
        Ok(())
    }

    pub fn rollback(&self) {
        self.db.execute_batch("ROLLBACK").ok();
    }

    pub fn in_transaction(&self) -> bool {
        !self.db.is_autocommit()
    }

    pub fn get(&self, kind: &str, key: &str) -> Result<Option<(Value, i64)>> {
        self.db
            .query_row(
                "SELECT data, version FROM items WHERE kind = ?1 AND key = ?2",
                params![kind, key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?
            .map(|(data, version)| Ok((serde_json::from_str(&data)?, version)))
            .transpose()
    }

    pub fn get_as<T: for<'de> Deserialize<'de>>(&self, kind: &str, key: &str) -> Result<Option<(T, i64)>> {
        self.get(kind, key)?
            .map(|(data, version)| Ok((serde_json::from_value(data)?, version)))
            .transpose()
    }

    /// Every item of a kind, by key.
    pub fn all(&self, kind: &str) -> Result<Vec<(Value, i64)>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT data, version FROM items WHERE kind = ?1 ORDER BY key")?;
        let rows = statement.query_map(params![kind], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.map(|row| {
            let (data, version) = row?;
            Ok((serde_json::from_str(&data)?, version))
        })
        .collect()
    }

    pub fn all_as<T: for<'de> Deserialize<'de>>(&self, kind: &str) -> Result<Vec<T>> {
        self.all(kind)?
            .into_iter()
            .map(|(data, _)| Ok(serde_json::from_value(data)?))
            .collect()
    }

    /// Set an item to `after`, or delete it with `None`, and record the
    /// revision. Nothing is recorded when nothing changes. Must be called
    /// inside a transaction.
    pub fn put(
        &self,
        actor: &str,
        kind: &str,
        key: &str,
        after: Option<Value>,
        message: &str,
        batch: &str,
    ) -> Result<Option<Revision>> {
        if !self.in_transaction() {
            bail!("internal: a change outside a transaction");
        }
        let current = self.get(kind, key)?;
        let (before, version) = match current {
            Some((data, version)) => (Some(data), version),
            None => (None, 0),
        };
        if before == after {
            return Ok(None);
        }
        let op = match (&before, &after) {
            (None, Some(_)) => "create",
            (Some(_), Some(_)) => "update",
            (Some(_), None) => "delete",
            (None, None) => return Ok(None),
        };
        let at = time::now_ms();
        let revision = Revision {
            id: new_revision_id(at),
            at,
            actor: actor.to_string(),
            kind: kind.to_string(),
            key: key.to_string(),
            op: op.to_string(),
            before: before.unwrap_or(Value::Null),
            after: after.unwrap_or(Value::Null),
            message: message.to_string(),
            batch: batch.to_string(),
        };
        self.set_item(kind, key, &revision.after, version + 1)?;
        self.insert_revision(&revision, false)?;
        Ok(Some(revision))
    }

    fn set_item(&self, kind: &str, key: &str, data: &Value, version: i64) -> Result<()> {
        if data.is_null() {
            self.db
                .execute("DELETE FROM items WHERE kind = ?1 AND key = ?2", params![kind, key])?;
        } else {
            self.db.execute(
                "INSERT INTO items (kind, key, data, version) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (kind, key) DO UPDATE SET data = excluded.data, version = excluded.version",
                params![kind, key, data.to_string(), version],
            )?;
        }
        Ok(())
    }

    fn insert_revision(&self, r: &Revision, journaled: bool) -> Result<()> {
        let text = |v: &Value| (!v.is_null()).then(|| v.to_string());
        self.db.execute(
            "INSERT INTO revisions (id, at, actor, kind, key, op, before, after, message, batch, journaled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                r.id,
                r.at,
                r.actor,
                r.kind,
                r.key,
                r.op,
                text(&r.before),
                text(&r.after),
                r.message,
                r.batch,
                journaled
            ],
        )?;
        Ok(())
    }

    fn revision_from(row: &Row) -> rusqlite::Result<Revision> {
        let json = |text: Option<String>| text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Ok(Revision {
            id: row.get("id")?,
            at: row.get("at")?,
            actor: row.get("actor")?,
            kind: row.get("kind")?,
            key: row.get("key")?,
            op: row.get("op")?,
            before: json(row.get("before")?),
            after: json(row.get("after")?),
            message: row.get("message")?,
            batch: row.get("batch")?,
        })
    }

    /// Revisions newest first, of one item when `key` is given (and of one
    /// kind when `kind` is given too).
    pub fn revisions(&self, kind: Option<&str>, key: Option<&str>, limit: u32) -> Result<Vec<Revision>> {
        let mut statement = self.db.prepare_cached(
            "SELECT * FROM revisions WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR key = ?2)
             ORDER BY seq DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(params![kind, key, limit], Self::revision_from)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A revision by ID or unique prefix of it.
    pub fn revision(&self, id: &str) -> Result<Revision> {
        let mut statement = self
            .db
            .prepare_cached("SELECT * FROM revisions WHERE id LIKE ?1 || '%' ORDER BY seq LIMIT 2")?;
        let found: Vec<Revision> = statement
            .query_map(params![id], Self::revision_from)?
            .collect::<rusqlite::Result<_>>()?;
        match found.len() {
            1 => Ok(found.into_iter().next().unwrap_or_else(|| unreachable!())),
            0 => bail!("there is no revision `{id}`"),
            _ => bail!("`{id}` names more than one revision: give more of it"),
        }
    }

    pub fn batch(&self, batch: &str) -> Result<Vec<Revision>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT * FROM revisions WHERE batch = ?1 ORDER BY seq")?;
        let rows = statement.query_map(params![batch], Self::revision_from)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Revisions not yet written to the journal, oldest first.
    pub fn unjournaled(&self) -> Result<Vec<Revision>> {
        let mut statement = self
            .db
            .prepare_cached("SELECT * FROM revisions WHERE journaled = 0 ORDER BY seq")?;
        let rows = statement.query_map([], Self::revision_from)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_journaled(&self, ids: &[String]) -> Result<()> {
        let mut statement = self
            .db
            .prepare_cached("UPDATE revisions SET journaled = 1 WHERE id = ?1")?;
        for id in ids {
            statement.execute(params![id])?;
        }
        Ok(())
    }

    pub fn has_revision(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM revisions WHERE id = ?1", params![id], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// All revisions, oldest first.
    pub fn all_revisions(&self) -> Result<Vec<Revision>> {
        let mut statement = self.db.prepare_cached("SELECT * FROM revisions ORDER BY seq")?;
        let rows = statement.query_map([], Self::revision_from)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replace everything with the result of replaying `revisions` in the
    /// order of their IDs, which is the order they were made in. The last
    /// write to an item wins. Used when the journal holds revisions made on
    /// another machine. Must be called inside a transaction.
    pub fn rebuild(&self, mut revisions: Vec<Revision>, journaled: impl Fn(&str) -> bool) -> Result<()> {
        revisions.sort_by(|a, b| a.id.cmp(&b.id));
        revisions.dedup_by(|a, b| a.id == b.id);
        self.db.execute_batch("DELETE FROM items; DELETE FROM revisions;")?;
        let mut versions = std::collections::HashMap::<(String, String), i64>::new();
        for revision in &revisions {
            let version = versions
                .entry((revision.kind.clone(), revision.key.clone()))
                .or_insert(0);
            *version += 1;
            self.set_item(&revision.kind, &revision.key, &revision.after, *version)?;
            self.insert_revision(revision, journaled(&revision.id))?;
        }
        Ok(())
    }

    /// The newest revision's sequence number: the viewer redraws when it moves.
    pub fn last_seq(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM revisions", [], |row| row.get(0))?)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_change_is_an_item_and_a_revision_together() {
        let store = Store::in_memory().unwrap();
        assert!(store.put("cli", "area", "SAFE", Some(json!({})), "", "").is_err());
        store.begin().unwrap();
        let first = store
            .put("cli", "area", "SAFE", Some(json!({"title": "Safety"})), "add", "b1")
            .unwrap()
            .unwrap();
        assert_eq!(first.op, "create");
        assert!(
            store
                .put("cli", "area", "SAFE", Some(json!({"title": "Safety"})), "", "b1")
                .unwrap()
                .is_none()
        );
        let second = store
            .put("mcp", "area", "SAFE", Some(json!({"title": "Safe"})), "", "b1")
            .unwrap()
            .unwrap();
        assert_eq!(second.before, json!({"title": "Safety"}));
        store.commit().unwrap();
        assert_eq!(store.get("area", "SAFE").unwrap().unwrap().1, 2);
        assert_eq!(store.revisions(None, Some("SAFE"), 10).unwrap().len(), 2);
        assert_eq!(store.revision(&second.id[..16]).unwrap().actor, "mcp");
        assert_eq!(store.batch("b1").unwrap().len(), 2);
        assert_eq!(store.unjournaled().unwrap().len(), 2);
    }

    #[test]
    fn a_rebuild_replays_in_order_and_last_write_wins() {
        let store = Store::in_memory().unwrap();
        let rev = |id: &str, after: Value| Revision {
            id: id.into(),
            at: 1,
            actor: "cli".into(),
            kind: "area".into(),
            key: "X".into(),
            op: "update".into(),
            before: Value::Null,
            after,
            message: String::new(),
            batch: String::new(),
        };
        store.begin().unwrap();
        store
            .rebuild(
                vec![
                    rev("0000000000002-b", json!({"n": 2})),
                    rev("0000000000001-a", json!({"n": 1})),
                ],
                |_| true,
            )
            .unwrap();
        store.commit().unwrap();
        assert_eq!(store.get("area", "X").unwrap().unwrap(), (json!({"n": 2}), 2));
        assert!(store.unjournaled().unwrap().is_empty());
    }
}
