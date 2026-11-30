//! Seeded mutants `m1`..`m4` for `r05_lifetimes_raii` Gate 4 mutation testing.

use std::mem::DropGuard;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn active_mutant() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogFrame<'a> {
    pub task_id: &'a str,
    pub tenant: &'a str,
    pub payload_raw: &'a str,
}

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
    pub fn parse(line: &'a str) -> Result<Self, FrameError> {
        let mid = active_mutant();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err(FrameError::EmptyLine);
        }

        // Mutant m1: splits on ALL `|` instead of `splitn(3, '|')`, corrupting/rejecting
        // payloads that contain embedded `|` characters.
        let (seg_task, seg_tenant, seg_payload) = if mid == "m1" {
            let parts: Vec<&'a str> = trimmed.split('|').collect();
            if parts.len() != 3 {
                return Err(FrameError::MalformedLayout);
            }
            (parts[0], parts[1], parts[2])
        } else {
            let mut parts = trimmed.splitn(3, '|');
            let a = parts.next().ok_or(FrameError::MalformedLayout)?;
            let b = parts.next().ok_or(FrameError::MalformedLayout)?;
            let c = parts.next().ok_or(FrameError::MalformedLayout)?;
            (a, b, c)
        };

        let raw_task = seg_task
            .strip_prefix("task_id=")
            .ok_or(FrameError::MalformedLayout)?;
        let raw_tenant = seg_tenant
            .strip_prefix("tenant=")
            .ok_or(FrameError::MalformedLayout)?;
        let raw_payload = seg_payload
            .strip_prefix("payload=")
            .ok_or(FrameError::MalformedLayout)?;

        // Mutant m2: checks `.is_empty()` BEFORE `.trim()`, letting whitespace-only
        // fields like `task_id=   ` slip through as blank slices.
        if mid == "m2" {
            if raw_task.is_empty() {
                return Err(FrameError::BlankField("task_id"));
            }
            if raw_tenant.is_empty() {
                return Err(FrameError::BlankField("tenant"));
            }
            if raw_payload.is_empty() {
                return Err(FrameError::BlankField("payload"));
            }
            return Ok(Self {
                task_id: raw_task.trim(),
                tenant: raw_tenant.trim(),
                payload_raw: raw_payload.trim(),
            });
        }

        let task_id = raw_task.trim();
        if task_id.is_empty() {
            return Err(FrameError::BlankField("task_id"));
        }
        let tenant = raw_tenant.trim();
        if tenant.is_empty() {
            return Err(FrameError::BlankField("tenant"));
        }
        let payload_raw = raw_payload.trim();
        if payload_raw.is_empty() {
            return Err(FrameError::BlankField("payload"));
        }

        Ok(Self {
            task_id,
            tenant,
            payload_raw,
        })
    }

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

pub fn parse_log_frame(line: &str) -> Result<LogFrame<'_>, FrameError> {
    LogFrame::parse(line)
}

pub fn parse_tenant_frames<'a>(
    raw_log: &'a str,
    tenant_filter: &str,
) -> Result<Vec<LogFrame<'a>>, FrameError> {
    let target = tenant_filter.trim();
    if target.is_empty() {
        return Err(FrameError::BlankField("tenant"));
    }
    let mut out = Vec::new();
    for line in raw_log.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let frame = LogFrame::parse(line)?;
        if frame.tenant == target {
            out.push(frame);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeaseError {
    #[error("invalid pool capacity or batch request")]
    InvalidRequest,
    #[error("pool exhausted: active={active}, capacity={capacity}")]
    Exhausted { active: usize, capacity: usize },
    #[error("injected batch failure at step {step}")]
    InjectedFailure { step: usize },
}

#[derive(Debug, Clone)]
pub struct SlotPool {
    capacity: usize,
    active: Arc<AtomicUsize>,
    committed: Arc<AtomicUsize>,
}

impl SlotPool {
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

    pub fn try_acquire(&self) -> Result<LeaseTicket, LeaseError> {
        self.reserve_raw()?;
        Ok(LeaseTicket {
            active: Arc::clone(&self.active),
            committed_counter: Arc::clone(&self.committed),
            is_committed: false,
        })
    }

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

#[derive(Debug)]
pub struct LeaseTicket {
    active: Arc<AtomicUsize>,
    committed_counter: Arc<AtomicUsize>,
    is_committed: bool,
}

impl LeaseTicket {
    pub fn commit(mut self) {
        self.committed_counter.fetch_add(1, Ordering::AcqRel);
        // Mutant m3: forgets to set `self.is_committed = true`, so dropping `self`
        // at the end of `commit()` erroneously decrements `active`!
        if active_mutant() != "m3" {
            self.is_committed = true;
        }
    }
}

impl Drop for LeaseTicket {
    fn drop(&mut self) {
        if !self.is_committed {
            self.active.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

pub fn acquire_batch(
    pool: &SlotPool,
    count: usize,
    fail_at: Option<usize>,
) -> Result<Vec<LeaseTicket>, LeaseError> {
    if count == 0 {
        return Err(LeaseError::InvalidRequest);
    }

    // Mutant m4: skips DropGuard rollback on partial failure, leaking reserved slots!
    if active_mutant() == "m4" {
        let mut reserved = 0usize;
        for step in 0..count {
            if fail_at == Some(step) {
                return Err(LeaseError::InjectedFailure { step });
            }
            pool.reserve_raw()?;
            reserved += 1;
        }
        return Ok((0..reserved)
            .map(|_| LeaseTicket {
                active: Arc::clone(&pool.active),
                committed_counter: Arc::clone(&pool.committed),
                is_committed: false,
            })
            .collect());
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
