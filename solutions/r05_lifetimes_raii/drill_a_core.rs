//! Reference Solution — Drill A (`r05_lifetimes_raii`):
//! Explicit lifetimes `'a`, zero-copy log slices, RAII `Drop`, and `std::mem::DropGuard`.

use std::mem::DropGuard;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

/// Zero-copy borrowed view over a single structured `taskledger` log line:
/// `task_id=<id>|tenant=<tenant>|payload=<raw_payload>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogFrame<'a> {
    pub task_id: &'a str,
    pub tenant: &'a str,
    pub payload_raw: &'a str,
}

/// Parsing errors for [`LogFrame`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("empty log frame")]
    EmptyLine,
    #[error("malformed frame layout: expected `task_id=...|tenant=...|payload=...`")]
    MalformedLayout,
    #[error("missing or blank field `{0}`")]
    BlankField(&'static str),
}

impl<'a> LogFrame<'a> {
    /// Parses a single `task_id=...|tenant=...|payload=...` line without copying
    /// string contents onto the heap.
    pub fn parse(line: &'a str) -> Result<Self, FrameError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err(FrameError::EmptyLine);
        }

        let mut parts = trimmed.splitn(3, '|');
        let seg_task = parts.next().ok_or(FrameError::MalformedLayout)?;
        let seg_tenant = parts.next().ok_or(FrameError::MalformedLayout)?;
        let seg_payload = parts.next().ok_or(FrameError::MalformedLayout)?;

        let task_id = seg_task
            .trim()
            .strip_prefix("task_id=")
            .ok_or(FrameError::MalformedLayout)?
            .trim();
        if task_id.is_empty() {
            return Err(FrameError::BlankField("task_id"));
        }

        let tenant = seg_tenant
            .trim()
            .strip_prefix("tenant=")
            .ok_or(FrameError::MalformedLayout)?
            .trim();
        if tenant.is_empty() {
            return Err(FrameError::BlankField("tenant"));
        }

        let payload_raw = seg_payload
            .trim()
            .strip_prefix("payload=")
            .ok_or(FrameError::MalformedLayout)?
            .trim();
        if payload_raw.is_empty() {
            return Err(FrameError::BlankField("payload"));
        }

        Ok(Self {
            task_id,
            tenant,
            payload_raw,
        })
    }

    /// Returns `true` iff every borrowed slice in `self` points inside the byte
    /// address range of `source`.
    pub fn is_subslice_of(&self, source: &str) -> bool {
        let base = source.as_ptr() as usize;
        let end = base.saturating_add(source.len());
        [self.task_id, self.tenant, self.payload_raw]
            .into_iter()
            .all(|part| {
                let p_start = part.as_ptr() as usize;
                let p_end = p_start.saturating_add(part.len());
                p_start >= base && p_end <= end
            })
    }
}

/// Convenience wrapper around [`LogFrame::parse`].
pub fn parse_log_frame(line: &str) -> Result<LogFrame<'_>, FrameError> {
    LogFrame::parse(line)
}

/// Parses all non-blank lines in `raw_log` matching `tenant_filter` (trimmed),
/// tying returned frame slices strictly to `'a` (`raw_log`) rather than
/// `tenant_filter`.
pub fn parse_tenant_frames<'a>(
    raw_log: &'a str,
    tenant_filter: &str,
) -> Result<Vec<LogFrame<'a>>, FrameError> {
    let target = tenant_filter.trim();
    if target.is_empty() {
        return Err(FrameError::BlankField("tenant"));
    }

    let mut matching = Vec::new();
    for line in raw_log.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let frame = LogFrame::parse(line)?;
        if frame.tenant == target {
            matching.push(frame);
        }
    }
    Ok(matching)
}

/// Errors returned by [`SlotPool`] and [`acquire_batch`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeaseError {
    #[error("invalid pool capacity or batch request")]
    InvalidRequest,
    #[error("pool exhausted: active={active}, capacity={capacity}")]
    Exhausted { active: usize, capacity: usize },
    #[error("injected batch failure at step {step}")]
    InjectedFailure { step: usize },
}

/// Bounded concurrency/resource slot pool tracked with lock-free atomics.
#[derive(Debug, Clone)]
pub struct SlotPool {
    capacity: usize,
    active: Arc<AtomicUsize>,
    committed: Arc<AtomicUsize>,
}

impl SlotPool {
    /// Creates a new pool with `capacity >= 1`.
    pub fn new(capacity: usize) -> Result<Self, LeaseError> {
        if capacity == 0 {
            return Err(LeaseError::InvalidRequest);
        }
        Ok(Self {
            capacity,
            active: Arc::new(AtomicUsize::new(0)),
            committed: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn active_leases(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    pub fn committed_leases(&self) -> usize {
        self.committed.load(Ordering::Acquire)
    }

    pub fn available_slots(&self) -> usize {
        self.capacity.saturating_sub(self.active_leases())
    }

    fn reserve_raw(&self) -> Result<(), LeaseError> {
        loop {
            let current = self.active.load(Ordering::Acquire);
            if current >= self.capacity {
                return Err(LeaseError::Exhausted {
                    active: current,
                    capacity: self.capacity,
                });
            }
            if self
                .active
                .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(());
            }
        }
    }

    fn release_raw(&self, count: usize) {
        if count > 0 {
            self.active.fetch_sub(count, Ordering::AcqRel);
        }
    }

    /// Reserves a single slot, returning an RAII [`LeaseTicket`] that rolls back
    /// `active_leases` on drop unless [`LeaseTicket::commit`] is called.
    pub fn try_acquire(&self) -> Result<LeaseTicket, LeaseError> {
        self.reserve_raw()?;
        Ok(LeaseTicket {
            active: Arc::clone(&self.active),
            committed_counter: Arc::clone(&self.committed),
            is_committed: false,
        })
    }

    /// Releases previously committed leases back to the pool.
    pub fn release_committed(&self, count: usize) -> Result<(), LeaseError> {
        if count == 0 {
            return Err(LeaseError::InvalidRequest);
        }
        loop {
            let cur_committed = self.committed.load(Ordering::Acquire);
            if cur_committed < count {
                return Err(LeaseError::InvalidRequest);
            }
            if self
                .committed
                .compare_exchange_weak(
                    cur_committed,
                    cur_committed - count,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                self.active.fetch_sub(count, Ordering::AcqRel);
                return Ok(());
            }
        }
    }
}

/// RAII lease reservation guard. Dropping an uncommitted ticket automatically
/// decrements [`SlotPool::active_leases`].
#[derive(Debug)]
pub struct LeaseTicket {
    active: Arc<AtomicUsize>,
    committed_counter: Arc<AtomicUsize>,
    is_committed: bool,
}

impl LeaseTicket {
    /// Marks this reservation as committed so `Drop` retains the active lease
    /// instead of rolling it back.
    pub fn commit(mut self) {
        self.committed_counter.fetch_add(1, Ordering::AcqRel);
        self.is_committed = true;
    }
}

impl Drop for LeaseTicket {
    fn drop(&mut self) {
        if !self.is_committed {
            self.active.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Acquires `count` slots atomically using `std::mem::DropGuard`, rolling back
/// 100% of partially acquired slots if `fail_at == Some(step)` triggers or the
/// pool becomes exhausted mid-batch.
pub fn acquire_batch(
    pool: &SlotPool,
    count: usize,
    fail_at: Option<usize>,
) -> Result<Vec<LeaseTicket>, LeaseError> {
    if count == 0 {
        return Err(LeaseError::InvalidRequest);
    }

    let mut guard = DropGuard::new(0usize, |reserved| {
        pool.release_raw(reserved);
    });

    for step in 0..count {
        if fail_at == Some(step) {
            return Err(LeaseError::InjectedFailure { step });
        }
        pool.reserve_raw()?;
        *guard += 1;
    }

    let reserved = DropGuard::dismiss(guard);
    Ok((0..reserved)
        .map(|_| LeaseTicket {
            active: Arc::clone(&pool.active),
            committed_counter: Arc::clone(&pool.committed),
            is_committed: false,
        })
        .collect())
}
