use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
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

/// Flawed AI-generated SQLite WAL batch replay port.
///
/// Audit targets:
/// - Uses default `DEFERRED` transaction (`conn.transaction()`) for check-then-insert,
///   triggering `SQLITE_BUSY` snapshot deadlocks under multi-threaded contention.
/// - Omits `PRAGMA journal_mode = WAL`, `busy_timeout = 5000`, and `foreign_keys = ON`.
/// - Uses `.unwrap()` and redundant `.clone()` calls.
/// - Fails to detect conflicting `payload_hash` values on duplicate `idempotency_key`s.
pub fn replay_wal_batch(
    db_path: &Path,
    entries: &[WalEntry],
) -> Result<ReplaySummary, StorageError> {
    let mut conn = Connection::open(db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS wal_entries (
            idempotency_key TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            fencing_token INTEGER NOT NULL,
            payload_hash TEXT NOT NULL,
            delta_credits INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS task_fences (
            task_id TEXT PRIMARY KEY,
            high_fence INTEGER NOT NULL
        );",
    )
    .unwrap();

    // BUG: Default DEFERRED transaction upgrades from shared reader to writer mid-flight.
    let tx = conn.transaction().unwrap();
    let mut statuses = Vec::new();

    for entry in entries {
        let key_copy = entry.idempotency_key.clone();
        let existing: Option<String> = tx
            .query_row(
                "SELECT payload_hash FROM wal_entries WHERE idempotency_key = ?1",
                params![key_copy.clone()],
                |row| row.get(0),
            )
            .optional()
            .unwrap();

        // BUG: Ignores payload_hash mismatch instead of returning StorageError::IdempotencyConflict!
        if existing.is_some() {
            statuses.push(EntryStatus {
                idempotency_key: key_copy,
                outcome: ApplyOutcome::DuplicateIgnored,
            });
            continue;
        }

        let current_fence: i64 = tx
            .query_row(
                "SELECT high_fence FROM task_fences WHERE task_id = ?1",
                params![entry.task_id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
            .unwrap_or(0);

        if (entry.fencing_token as i64) <= current_fence {
            statuses.push(EntryStatus {
                idempotency_key: key_copy,
                outcome: ApplyOutcome::StaleFenceRejected,
            });
            continue;
        }

        tx.execute(
            "INSERT INTO wal_entries (idempotency_key, task_id, fencing_token, payload_hash, delta_credits)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                key_copy,
                entry.task_id,
                entry.fencing_token as i64,
                entry.payload_hash,
                entry.delta_credits
            ],
        )
        .unwrap();

        tx.execute(
            "INSERT INTO task_fences (task_id, high_fence) VALUES (?1, ?2)
             ON CONFLICT(task_id) DO UPDATE SET high_fence = excluded.high_fence",
            params![entry.task_id, entry.fencing_token as i64],
        )
        .unwrap();

        statuses.push(EntryStatus {
            idempotency_key: entry.idempotency_key.clone(),
            outcome: ApplyOutcome::Applied,
        });
    }

    tx.commit().unwrap();

    let total_credits: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(delta_credits), 0) FROM wal_entries",
            [],
            |row| row.get(0),
        )
        .unwrap();

    let mut high_fence = BTreeMap::new();
    let mut stmt = conn
        .prepare("SELECT task_id, high_fence FROM task_fences")
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            let tid: String = row.get(0)?;
            let fence: i64 = row.get(1)?;
            Ok((tid, fence as u64))
        })
        .unwrap();
    for pair in rows {
        let (tid, fence) = pair.unwrap();
        high_fence.insert(tid, fence);
    }

    Ok(ReplaySummary {
        total_credits,
        high_fence,
        statuses,
    })
}
