use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::drill_a_core::{ApplyOutcome, StorageError, WalEntry};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryStatus {
    pub idempotency_key: String,
    pub outcome: ApplyOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaySummary {
    pub total_credits: i64,
    pub high_fence: BTreeMap<String, u64>,
    pub statuses: Vec<EntryStatus>,
}

fn open_wal_connection(db_path: &Path) -> Result<Connection, StorageError> {
    let mut conn = Connection::open(db_path)?;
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
    Ok(conn)
}

pub fn replay_wal_batch(
    db_path: &Path,
    entries: &[WalEntry],
) -> Result<ReplaySummary, StorageError> {
    let mut conn = open_wal_connection(db_path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut statuses = Vec::with_capacity(entries.len());

    for entry in entries {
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

        let existing_hash: Option<String> = tx
            .query_row(
                "SELECT payload_hash FROM wal_entries WHERE idempotency_key = ?1",
                params![&entry.idempotency_key],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(stored_hash) = existing_hash {
            if stored_hash == entry.payload_hash {
                statuses.push(EntryStatus {
                    idempotency_key: entry.idempotency_key.clone(),
                    outcome: ApplyOutcome::DuplicateIgnored,
                });
                continue;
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

        if entry.fencing_token <= current_fence {
            statuses.push(EntryStatus {
                idempotency_key: entry.idempotency_key.clone(),
                outcome: ApplyOutcome::StaleFenceRejected,
            });
            continue;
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

        statuses.push(EntryStatus {
            idempotency_key: entry.idempotency_key.clone(),
            outcome: ApplyOutcome::Applied,
        });
    }

    let total_credits: i64 = tx.query_row(
        "SELECT total_credits FROM ledger_totals WHERE singleton_id = 1",
        [],
        |row| row.get(0),
    )?;

    let mut high_fence = BTreeMap::new();
    {
        let mut stmt =
            tx.prepare("SELECT task_id, high_fence FROM task_fences ORDER BY task_id ASC")?;
        let rows = stmt.query_map([], |row| {
            let tid: String = row.get(0)?;
            let fence: i64 = row.get(1)?;
            Ok((tid, u64::try_from(fence).unwrap_or(0)))
        })?;
        for pair in rows {
            let (tid, fence) = pair?;
            high_fence.insert(tid, fence);
        }
    }

    tx.commit()?;

    Ok(ReplaySummary {
        total_credits,
        high_fence,
        statuses,
    })
}
