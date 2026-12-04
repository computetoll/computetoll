//! Local SQLite store: lease records, replay nonces and the audit log.
//!
//! # Audit integrity
//!
//! Audit events form a SHA-256 hash chain: each event's hash covers its
//! content and the previous event's hash. `verify_chain` detects edits,
//! insertions and deletions made without recomputing the chain. This is
//! **tamper-evident, not tamper-proof**: anyone with write access to the
//! database file can rewrite the entire chain. External anchoring (e.g.
//! signed checkpoints) is future work.
//!
//! # Privacy
//!
//! Events record identifiers, decisions, prices, states and errors only. They
//! never contain prompts, model inputs/outputs, documents, browsing history,
//! credentials or unrelated process data.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("duplicate {0}")]
    Duplicate(&'static str),
    #[error("record changed concurrently; retry")]
    Conflict,
    #[error("corrupt record: {0}")]
    Corrupt(String),
    #[error("database schema version {0} is newer than this build supports")]
    UnsupportedSchema(i64),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Fixed-width UTC RFC 3339 with milliseconds, so strings sort chronologically.
pub fn ts(t: Timestamp) -> String {
    t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Indexed columns plus the full lease record as JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseRow {
    pub id: String,
    pub request_id: String,
    pub request_hash: String,
    pub nonce: String,
    pub requester_id: String,
    pub state: String,
    /// Devices this lease holds while in a capacity-holding state.
    pub devices: Vec<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub record: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub seq: i64,
    pub ts: String,
    pub kind: String,
    pub lease_id: Option<String>,
    pub request_id: Option<String>,
    pub data: serde_json::Value,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct EventFilter {
    pub lease_id: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChainReport {
    pub events: u64,
    pub ok: bool,
    pub first_bad_seq: Option<i64>,
    pub detail: String,
}

pub struct Store {
    conn: Connection,
}

/// Read/write operations, usable on a plain connection or inside a transaction.
pub struct Db<'a>(&'a Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path)?;
        Store::init(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchema(version));
        }
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS leases (
                    id TEXT PRIMARY KEY,
                    request_id TEXT NOT NULL UNIQUE,
                    request_hash TEXT NOT NULL,
                    nonce TEXT NOT NULL UNIQUE,
                    requester_id TEXT NOT NULL,
                    state TEXT NOT NULL,
                    devices TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    record TEXT NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS leases_state ON leases(state);
                 CREATE TABLE IF NOT EXISTS audit_events (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    lease_id TEXT,
                    request_id TEXT,
                    data TEXT NOT NULL,
                    prev_hash TEXT NOT NULL,
                    hash TEXT NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS audit_lease ON audit_events(lease_id);
                 CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        Ok(Store { conn })
    }

    pub fn db(&self) -> Db<'_> {
        Db(&self.conn)
    }

    /// Run `f` in an IMMEDIATE transaction, serialising writers across
    /// processes. Commits only if `f` succeeds.
    pub fn transaction<T, E>(
        &mut self,
        f: impl FnOnce(&Db<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E>
    where
        E: From<StoreError>,
    {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let out = f(&Db(&tx))?;
        tx.commit().map_err(StoreError::from)?;
        Ok(out)
    }
}

fn map_unique(e: rusqlite::Error) -> StoreError {
    if let rusqlite::Error::SqliteFailure(err, Some(msg)) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            if msg.contains("leases.nonce") {
                return StoreError::Duplicate("nonce");
            }
            if msg.contains("leases.request_id") {
                return StoreError::Duplicate("request id");
            }
            if msg.contains("leases.id") {
                return StoreError::Duplicate("lease id");
            }
        }
    }
    StoreError::Sqlite(e)
}

fn row_to_lease(r: &rusqlite::Row<'_>) -> rusqlite::Result<(LeaseRow, String, String, String)> {
    Ok((
        LeaseRow {
            id: r.get(0)?,
            request_id: r.get(1)?,
            request_hash: r.get(2)?,
            nonce: r.get(3)?,
            requester_id: r.get(4)?,
            state: r.get(5)?,
            devices: Vec::new(),
            created_at: Timestamp::MIN,
            updated_at: Timestamp::MIN,
            record: r.get(9)?,
        },
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
    ))
}

fn finish_lease(
    (mut row, devices, created, updated): (LeaseRow, String, String, String),
) -> Result<LeaseRow> {
    row.devices = serde_json::from_str(&devices).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let parse = |s: &str| {
        s.parse::<Timestamp>()
            .map_err(|e| StoreError::Corrupt(e.to_string()))
    };
    row.created_at = parse(&created)?;
    row.updated_at = parse(&updated)?;
    Ok(row)
}

const LEASE_COLS: &str = "id, request_id, request_hash, nonce, requester_id, state, devices, created_at, updated_at, record";

fn event_hash(
    prev: &str,
    ts: &str,
    kind: &str,
    lease: Option<&str>,
    request: Option<&str>,
    data: &str,
) -> String {
    let mut h = Sha256::new();
    for part in [
        prev,
        ts,
        kind,
        lease.unwrap_or(""),
        request.unwrap_or(""),
        data,
    ] {
        h.update(part.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

impl Db<'_> {
    pub fn insert_lease(&self, row: &LeaseRow) -> Result<()> {
        let devices =
            serde_json::to_string(&row.devices).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        self.0
            .execute(
                &format!("INSERT INTO leases ({LEASE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
                params![
                    row.id,
                    row.request_id,
                    row.request_hash,
                    row.nonce,
                    row.requester_id,
                    row.state,
                    devices,
                    ts(row.created_at),
                    ts(row.updated_at),
                    row.record
                ],
            )
            .map_err(map_unique)?;
        Ok(())
    }

    /// Compare-and-swap on `state`: fails with [`StoreError::Conflict`] if the
    /// lease is no longer in `expected_state`. Prevents double transitions.
    pub fn update_lease(&self, row: &LeaseRow, expected_state: &str) -> Result<()> {
        let devices =
            serde_json::to_string(&row.devices).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let n = self.0.execute(
            "UPDATE leases SET state = ?1, devices = ?2, updated_at = ?3, record = ?4 WHERE id = ?5 AND state = ?6",
            params![row.state, devices, ts(row.updated_at), row.record, row.id, expected_state],
        )?;
        if n == 1 {
            Ok(())
        } else {
            Err(StoreError::Conflict)
        }
    }

    pub fn get_lease(&self, id: &str) -> Result<Option<LeaseRow>> {
        self.0
            .query_row(
                &format!("SELECT {LEASE_COLS} FROM leases WHERE id = ?1"),
                [id],
                row_to_lease,
            )
            .optional()?
            .map(finish_lease)
            .transpose()
    }

    pub fn get_lease_by_request_id(&self, request_id: &str) -> Result<Option<LeaseRow>> {
        self.0
            .query_row(
                &format!("SELECT {LEASE_COLS} FROM leases WHERE request_id = ?1"),
                [request_id],
                row_to_lease,
            )
            .optional()?
            .map(finish_lease)
            .transpose()
    }

    pub fn nonce_used(&self, nonce: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM leases WHERE nonce = ?1)",
            [nonce],
            |r| r.get(0),
        )?)
    }

    /// Leases in the given states (all if empty), newest first.
    pub fn list_leases(&self, states: &[&str], limit: u32) -> Result<Vec<LeaseRow>> {
        let mut sql = format!("SELECT {LEASE_COLS} FROM leases");
        if !states.is_empty() {
            let placeholders: Vec<String> = (1..=states.len()).map(|i| format!("?{i}")).collect();
            sql.push_str(&format!(" WHERE state IN ({})", placeholders.join(", ")));
        }
        sql.push_str(&format!(" ORDER BY created_at DESC, id LIMIT {limit}"));
        let mut stmt = self.0.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(states.iter()), row_to_lease)?;
        rows.map(|r| finish_lease(r?)).collect()
    }

    pub fn append_event(
        &self,
        at: Timestamp,
        kind: &str,
        lease_id: Option<&str>,
        request_id: Option<&str>,
        data: &serde_json::Value,
    ) -> Result<i64> {
        let prev: String = self
            .0
            .query_row(
                "SELECT hash FROM audit_events ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .map_or_else(|| self.anchor(), Ok)?;
        let t = ts(at);
        let data = serde_json::to_string(data).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let hash = event_hash(&prev, &t, kind, lease_id, request_id, &data);
        self.0.execute(
            "INSERT INTO audit_events (ts, kind, lease_id, request_id, data, prev_hash, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![t, kind, lease_id, request_id, data, prev, hash],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    fn anchor(&self) -> Result<String> {
        Ok(self
            .0
            .query_row(
                "SELECT value FROM meta WHERE key = 'chain_anchor'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| GENESIS.to_string()))
    }

    pub fn list_events(&self, filter: &EventFilter) -> Result<Vec<AuditEvent>> {
        let mut sql = String::from(
            "SELECT seq, ts, kind, lease_id, request_id, data, prev_hash, hash FROM audit_events WHERE 1=1",
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(l) = &filter.lease_id {
            args.push(l.clone());
            sql.push_str(&format!(" AND lease_id = ?{}", args.len()));
        }
        if let Some(k) = &filter.kind {
            args.push(k.clone());
            sql.push_str(&format!(" AND kind = ?{}", args.len()));
        }
        sql.push_str(" ORDER BY seq DESC");
        if let Some(n) = filter.limit {
            sql.push_str(&format!(" LIMIT {n}"));
        }
        let mut stmt = self.0.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (seq, ts, kind, lease_id, request_id, data, prev_hash, hash) = r?;
            out.push(AuditEvent {
                seq,
                ts,
                kind,
                lease_id,
                request_id,
                data: serde_json::from_str(&data)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?,
                prev_hash,
                hash,
            });
        }
        out.reverse();
        Ok(out)
    }

    /// Recompute the hash chain from the anchor.
    pub fn verify_chain(&self) -> Result<ChainReport> {
        let mut stmt = self
            .0
            .prepare("SELECT seq, ts, kind, lease_id, request_id, data, prev_hash, hash FROM audit_events ORDER BY seq")?;
        let mut rows = stmt.query([])?;
        let mut expected_prev = self.anchor()?;
        let mut n = 0u64;
        while let Some(r) = rows.next()? {
            n += 1;
            let seq: i64 = r.get(0)?;
            let (t, kind): (String, String) = (r.get(1)?, r.get(2)?);
            let (lease, req): (Option<String>, Option<String>) = (r.get(3)?, r.get(4)?);
            let (data, prev, hash): (String, String, String) = (r.get(5)?, r.get(6)?, r.get(7)?);
            if prev != expected_prev {
                return Ok(ChainReport {
                    events: n,
                    ok: false,
                    first_bad_seq: Some(seq),
                    detail: "previous-hash link broken (event removed or inserted)".into(),
                });
            }
            if event_hash(&prev, &t, &kind, lease.as_deref(), req.as_deref(), &data) != hash {
                return Ok(ChainReport {
                    events: n,
                    ok: false,
                    first_bad_seq: Some(seq),
                    detail: "event content does not match its hash (event modified)".into(),
                });
            }
            expected_prev = hash;
        }
        Ok(ChainReport {
            events: n,
            ok: true,
            first_bad_seq: None,
            detail: "hash chain intact".into(),
        })
    }

    /// Delete events and terminal leases older than `retention`. The hash of
    /// the last deleted event becomes the new chain anchor.
    pub fn prune(
        &self,
        now: Timestamp,
        retention: Duration,
        terminal_states: &[&str],
    ) -> Result<(u64, u64)> {
        let cutoff = ts(now.saturating_sub(retention).unwrap_or(Timestamp::MIN));
        let last_deleted: Option<String> = self
            .0
            .query_row(
                "SELECT hash FROM audit_events WHERE ts < ?1 ORDER BY seq DESC LIMIT 1",
                [&cutoff],
                |r| r.get(0),
            )
            .optional()?;
        let mut events = 0;
        if let Some(anchor) = last_deleted {
            let max_seq: i64 = self.0.query_row(
                "SELECT seq FROM audit_events WHERE hash = ?1",
                [&anchor],
                |r| r.get(0),
            )?;
            events = self
                .0
                .execute("DELETE FROM audit_events WHERE seq <= ?1", [max_seq])?
                as u64;
            self.0.execute(
                "INSERT INTO meta (key, value) VALUES ('chain_anchor', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [&anchor],
            )?;
        }
        let mut leases = 0;
        for st in terminal_states {
            leases += self.0.execute(
                "DELETE FROM leases WHERE state = ?1 AND updated_at < ?2",
                params![st, cutoff],
            )? as u64;
        }
        Ok((events, leases))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn t0() -> Timestamp {
        "2026-12-02T12:00:00Z".parse().unwrap()
    }

    fn row(id: &str, nonce: &str) -> LeaseRow {
        LeaseRow {
            id: id.into(),
            request_id: format!("req_{id}"),
            request_hash: "h".into(),
            nonce: nonce.into(),
            requester_id: "acme".into(),
            state: "quoted".into(),
            devices: vec!["mock:0".into()],
            created_at: t0(),
            updated_at: t0(),
            record: "{}".into(),
        }
    }

    #[test]
    fn insert_get_and_duplicates() {
        let s = Store::open_in_memory().unwrap();
        let db = s.db();
        db.insert_lease(&row("a", "nonce-a")).unwrap();
        assert_eq!(
            db.get_lease("a").unwrap().unwrap().devices,
            vec!["mock:0".to_string()]
        );
        assert!(db.nonce_used("nonce-a").unwrap());
        assert!(matches!(
            db.insert_lease(&row("b", "nonce-a")),
            Err(StoreError::Duplicate("nonce"))
        ));
        let mut dup = row("c", "nonce-c");
        dup.request_id = "req_a".into();
        assert!(matches!(
            db.insert_lease(&dup),
            Err(StoreError::Duplicate("request id"))
        ));
    }

    #[test]
    fn compare_and_swap_prevents_double_transition() {
        let s = Store::open_in_memory().unwrap();
        let db = s.db();
        db.insert_lease(&row("a", "n1")).unwrap();
        let mut r = db.get_lease("a").unwrap().unwrap();
        r.state = "authorized".into();
        db.update_lease(&r, "quoted").unwrap();
        assert!(matches!(
            db.update_lease(&r, "quoted"),
            Err(StoreError::Conflict)
        ));
    }

    #[test]
    fn hash_chain_detects_tampering() {
        let s = Store::open_in_memory().unwrap();
        let db = s.db();
        for i in 0..5 {
            db.append_event(t0(), "test", Some("a"), None, &json!({"i": i}))
                .unwrap();
        }
        assert!(db.verify_chain().unwrap().ok);
        s.conn
            .execute(
                "UPDATE audit_events SET data = '{\"i\":99}' WHERE seq = 3",
                [],
            )
            .unwrap();
        let r = s.db().verify_chain().unwrap();
        assert!(!r.ok);
        assert_eq!(r.first_bad_seq, Some(3));
    }

    #[test]
    fn hash_chain_detects_deletion() {
        let s = Store::open_in_memory().unwrap();
        for i in 0..4 {
            s.db()
                .append_event(t0(), "test", None, None, &json!({"i": i}))
                .unwrap();
        }
        s.conn
            .execute("DELETE FROM audit_events WHERE seq = 2", [])
            .unwrap();
        assert!(!s.db().verify_chain().unwrap().ok);
    }

    #[test]
    fn prune_keeps_chain_verifiable() {
        let s = Store::open_in_memory().unwrap();
        let db = s.db();
        let old = t0()
            .saturating_sub(Duration::from_secs(400 * 86_400))
            .unwrap();
        db.append_event(old, "old", None, None, &json!({})).unwrap();
        db.append_event(old, "old", None, None, &json!({})).unwrap();
        db.append_event(t0(), "new", None, None, &json!({}))
            .unwrap();
        let (events, _) = db
            .prune(t0(), Duration::from_secs(365 * 86400), &["completed"])
            .unwrap();
        assert_eq!(events, 2);
        let r = db.verify_chain().unwrap();
        assert!(r.ok, "{r:?}");
        assert_eq!(r.events, 1);
        db.append_event(t0(), "after", None, None, &json!({}))
            .unwrap();
        assert!(db.verify_chain().unwrap().ok);
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        {
            let s = Store::open(&path).unwrap();
            s.db().insert_lease(&row("a", "n1")).unwrap();
            s.db()
                .append_event(t0(), "k", Some("a"), None, &json!({"x": 1}))
                .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert!(s.db().get_lease("a").unwrap().is_some());
        assert_eq!(
            s.db().list_events(&EventFilter::default()).unwrap().len(),
            1
        );
        assert!(s.db().verify_chain().unwrap().ok);
    }

    #[test]
    fn transaction_rolls_back_on_error() {
        let mut s = Store::open_in_memory().unwrap();
        let r: std::result::Result<(), StoreError> = s.transaction(|db| {
            db.insert_lease(&row("a", "n1"))?;
            Err(StoreError::Conflict)
        });
        assert!(r.is_err());
        assert!(s.db().get_lease("a").unwrap().is_none());
    }
}
