use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalEntry {
    pub idempotency_key: String,
    pub task_id: String,
    pub fencing_token: u64,
    pub payload_hash: String,
    pub delta_credits: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApplyOutcome {
    Applied,
    DuplicateIgnored,
    StaleFenceRejected,
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("idempotency conflict for key: {0}")]
    IdempotencyConflict(String),
    #[error("invalid entry field: {0}")]
    InvalidEntry(&'static str),
}

pub struct DurableLedger {
    conn: Connection,
}

fn configure_and_migrate(conn: &mut Connection) -> Result<(), StorageError> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    let _mode: String = conn.query_row("PRAGMA journal_mode = WAL;", [], |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_fences (
            task_id TEXT PRIMARY KEY NOT NULL,
            high_fence INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS wal_entries (
            idempotency_key TEXT PRIMARY KEY NOT NULL,
            task_id TEXT NOT NULL,
            fencing_token INTEGER NOT NULL,
            payload_hash TEXT NOT NULL,
            delta_credits INTEGER NOT NULL,
            FOREIGN KEY (task_id) REFERENCES task_fences(task_id)
        );
        CREATE TABLE IF NOT EXISTS ledger_totals (
            singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
            total_credits INTEGER NOT NULL
        );
        INSERT OR IGNORE INTO ledger_totals (singleton_id, total_credits) VALUES (1, 0);",
    )?;
    tx.commit()?;
    Ok(())
}

impl DurableLedger {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let mut conn = Connection::open(path)?;
        configure_and_migrate(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        configure_and_migrate(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn apply_entry(&mut self, entry: &WalEntry) -> Result<ApplyOutcome, StorageError> {
        if entry.idempotency_key.trim().is_empty() {
            return Err(StorageError::InvalidEntry("idempotency_key"));
        }
        if entry.task_id.trim().is_empty() {
            return Err(StorageError::InvalidEntry("task_id"));
        }
        if entry.payload_hash.trim().is_empty() {
            return Err(StorageError::InvalidEntry("payload_hash"));
        }
        let fence_i64 = i64::try_from(entry.fencing_token)
            .map_err(|_| StorageError::InvalidEntry("fencing_token"))?;

        let mid = std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Mutant m4: checks per-task fencing token BEFORE checking idempotency_key,
        // breaking out-of-order duplicate replay after a newer entry raised high_fence.
        if mid == "m4" {
            let current_fence_i64: i64 = tx
                .query_row(
                    "SELECT high_fence FROM task_fences WHERE task_id = ?1",
                    params![&entry.task_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            let current_fence = u64::try_from(current_fence_i64).unwrap_or(0);
            if entry.fencing_token <= current_fence {
                tx.commit()?;
                return Ok(ApplyOutcome::StaleFenceRejected);
            }
        }

        let existing_hash: Option<String> = tx
            .query_row(
                "SELECT payload_hash FROM wal_entries WHERE idempotency_key = ?1",
                params![&entry.idempotency_key],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(stored_hash) = existing_hash {
            // Mutant m2: silently ignores conflicting payload_hash on duplicate idempotency_key.
            if stored_hash == entry.payload_hash || mid == "m2" {
                // Mutant m1: double-counts delta_credits on idempotent duplicate replay.
                if mid == "m1" {
                    tx.execute(
                        "UPDATE ledger_totals SET total_credits = total_credits + ?1 WHERE singleton_id = 1",
                        params![entry.delta_credits],
                    )?;
                }
                tx.commit()?;
                return Ok(ApplyOutcome::DuplicateIgnored);
            }
            return Err(StorageError::IdempotencyConflict(
                entry.idempotency_key.clone(),
            ));
        }

        let current_fence_i64: i64 = tx
            .query_row(
                "SELECT high_fence FROM task_fences WHERE task_id = ?1",
                params![&entry.task_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let current_fence = u64::try_from(current_fence_i64).unwrap_or(0);

        // Mutant m3: uses `<` instead of `<=`, permitting duplicate equal fencing tokens.
        let is_stale = if mid == "m3" {
            entry.fencing_token < current_fence
        } else {
            entry.fencing_token <= current_fence
        };

        if is_stale {
            tx.commit()?;
            return Ok(ApplyOutcome::StaleFenceRejected);
        }

        tx.execute(
            "INSERT INTO task_fences (task_id, high_fence) VALUES (?1, ?2)
             ON CONFLICT(task_id) DO UPDATE SET high_fence = excluded.high_fence",
            params![&entry.task_id, fence_i64],
        )?;
        tx.execute(
            "INSERT INTO wal_entries (idempotency_key, task_id, fencing_token, payload_hash, delta_credits)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                &entry.idempotency_key,
                &entry.task_id,
                fence_i64,
                &entry.payload_hash,
                entry.delta_credits
            ],
        )?;
        tx.execute(
            "UPDATE ledger_totals SET total_credits = total_credits + ?1 WHERE singleton_id = 1",
            params![entry.delta_credits],
        )?;
        tx.commit()?;

        Ok(ApplyOutcome::Applied)
    }

    pub fn total_credits(&self) -> Result<i64, StorageError> {
        let total: i64 = self.conn.query_row(
            "SELECT total_credits FROM ledger_totals WHERE singleton_id = 1",
            [],
            |row| row.get(0),
        )?;
        Ok(total)
    }

    pub fn high_fence(&self, task_id: &str) -> Result<u64, StorageError> {
        let fence: i64 = self
            .conn
            .query_row(
                "SELECT high_fence FROM task_fences WHERE task_id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        Ok(u64::try_from(fence).unwrap_or(0))
    }

    pub fn high_fences(&self) -> Result<BTreeMap<String, u64>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT task_id, high_fence FROM task_fences ORDER BY task_id ASC")?;
        let rows = stmt.query_map([], |row| {
            let tid: String = row.get(0)?;
            let fence: i64 = row.get(1)?;
            Ok((tid, u64::try_from(fence).unwrap_or(0)))
        })?;
        let mut out = BTreeMap::new();
        for pair in rows {
            let (tid, fence) = pair?;
            out.insert(tid, fence);
        }
        Ok(out)
    }

    pub fn journal_mode(&self) -> Result<String, StorageError> {
        let mode: String = self
            .conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))?;
        Ok(mode)
    }

    pub fn busy_timeout_ms(&self) -> Result<i64, StorageError> {
        let timeout: i64 = self
            .conn
            .query_row("PRAGMA busy_timeout;", [], |row| row.get(0))?;
        Ok(timeout)
    }
}
