use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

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

impl DurableLedger {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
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
        let _ = &self.conn;
        Err(StorageError::InvalidEntry("starter_unimplemented"))
    }

    pub fn total_credits(&self) -> Result<i64, StorageError> {
        let _ = &self.conn;
        Ok(0)
    }

    pub fn high_fence(&self, task_id: &str) -> Result<u64, StorageError> {
        let _ = (&self.conn, task_id);
        Ok(0)
    }

    pub fn high_fences(&self) -> Result<BTreeMap<String, u64>, StorageError> {
        let _ = &self.conn;
        Ok(BTreeMap::new())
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
