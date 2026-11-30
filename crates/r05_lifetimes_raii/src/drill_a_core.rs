//! Drill A (Cold-Turkey Core): Explicit lifetimes `'a`, zero-copy log slices,
//! deterministic RAII `Drop`, and Rust 1.100 `std::mem::DropGuard`.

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
    pub fn parse(_line: &'a str) -> Result<Self, FrameError> {
        Err(FrameError::EmptyLine)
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
    _raw_log: &'a str,
    _tenant_filter: &str,
) -> Result<Vec<LogFrame<'a>>, FrameError> {
    Err(FrameError::EmptyLine)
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

    /// Reserves a single slot, returning an RAII [`LeaseTicket`] that rolls back
    /// `active_leases` on drop unless [`LeaseTicket::commit`] is called.
    pub fn try_acquire(&self) -> Result<LeaseTicket, LeaseError> {
        Err(LeaseError::Exhausted {
            active: self.active_leases(),
            capacity: self.capacity,
        })
    }

    /// Releases previously committed leases back to the pool.
    pub fn release_committed(&self, _count: usize) -> Result<(), LeaseError> {
        Err(LeaseError::InvalidRequest)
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
        let _ = (&self.active, &self.committed_counter);
        self.is_committed = true;
    }
}

impl Drop for LeaseTicket {
    fn drop(&mut self) {
        let _ = (&self.active, &self.committed_counter, self.is_committed);
    }
}

/// Acquires `count` slots atomically using `std::mem::DropGuard`, rolling back
/// 100% of partially acquired slots if `fail_at == Some(step)` triggers or the
/// pool becomes exhausted mid-batch.
pub fn acquire_batch(
    _pool: &SlotPool,
    _count: usize,
    _fail_at: Option<usize>,
) -> Result<Vec<LeaseTicket>, LeaseError> {
    Err(LeaseError::InvalidRequest)
}
