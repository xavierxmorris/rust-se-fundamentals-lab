//! Seeded mutants `m1`..`m4` for `r07_differential_testing` Gate 4 mutation testing.

use std::collections::{BTreeMap, BTreeSet};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn active_mutant() -> String {
    std::env::var("TASKLEDGER_MUTANT_ID").unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub tenant: String,
    pub fingerprint: String,
    pub state: String,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintMismatch {
    pub task_id: String,
    pub legacy_fingerprint: String,
    pub candidate_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDrift {
    pub task_id: String,
    pub legacy_state: String,
    pub candidate_state: String,
    pub legacy_attempt: u32,
    pub candidate_attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffReport {
    pub missing_in_candidate: Vec<String>,
    pub extra_in_candidate: Vec<String>,
    pub fingerprint_mismatches: Vec<FingerprintMismatch>,
    pub state_drifts: Vec<StateDrift>,
}

impl DiffReport {
    pub fn is_clean(&self) -> bool {
        self.missing_in_candidate.is_empty()
            && self.extra_in_candidate.is_empty()
            && self.fingerprint_mismatches.is_empty()
            && self.state_drifts.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NormalizedPlan {
    entries: BTreeMap<String, TaskSnapshot>,
}

impl NormalizedPlan {
    pub fn from_snapshots(snapshots: &[TaskSnapshot]) -> Self {
        let mut entries = BTreeMap::new();
        for snap in snapshots {
            let tid = snap.task_id.trim();
            if tid.is_empty() {
                continue;
            }
            entries.insert(
                tid.to_string(),
                TaskSnapshot {
                    task_id: tid.to_string(),
                    tenant: snap.tenant.trim().to_string(),
                    fingerprint: snap.fingerprint.trim().to_string(),
                    state: snap.state.trim().to_string(),
                    attempt: snap.attempt,
                },
            );
        }
        Self { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn ordered_tasks(&self) -> Vec<&TaskSnapshot> {
        self.entries.values().collect()
    }

    pub fn digest_hex(&self) -> String {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for snap in self.entries.values() {
            let line = format!(
                "{}|{}|{}|{}|{}\n",
                snap.task_id, snap.tenant, snap.fingerprint, snap.state, snap.attempt
            );
            for &b in line.as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{h:016x}")
    }
}

pub fn reconcile_snapshots(legacy: &[TaskSnapshot], candidate: &[TaskSnapshot]) -> DiffReport {
    let mid = active_mutant();
    let leg_plan = NormalizedPlan::from_snapshots(legacy);
    let cand_plan = NormalizedPlan::from_snapshots(candidate);

    let mut report = DiffReport::default();

    // Mutant m4: collects `missing_in_candidate` in raw caller slice order instead of sorted order!
    if mid == "m4" {
        let mut seen = BTreeSet::new();
        for snap in legacy {
            let tid = snap.task_id.trim();
            if !tid.is_empty()
                && seen.insert(tid.to_string())
                && !cand_plan.entries.contains_key(tid)
            {
                report.missing_in_candidate.push(tid.to_string());
            }
        }
    }

    let mut all_ids: BTreeSet<&String> = BTreeSet::new();
    all_ids.extend(leg_plan.entries.keys());
    all_ids.extend(cand_plan.entries.keys());

    for id in all_ids {
        match (leg_plan.entries.get(id), cand_plan.entries.get(id)) {
            (Some(_), None) => {
                if mid != "m4" {
                    report.missing_in_candidate.push(id.clone());
                }
            }
            (None, Some(_)) => {
                report.extra_in_candidate.push(id.clone());
            }
            (Some(l), Some(c)) => {
                let fp_diff = l.fingerprint != c.fingerprint;
                let state_diff = l.state != c.state || l.attempt != c.attempt;

                // Mutant m2: uses `else if`, masking state drift whenever fingerprint mismatches!
                if mid == "m2" {
                    if fp_diff {
                        report.fingerprint_mismatches.push(FingerprintMismatch {
                            task_id: id.clone(),
                            legacy_fingerprint: l.fingerprint.clone(),
                            candidate_fingerprint: c.fingerprint.clone(),
                        });
                    } else if state_diff {
                        report.state_drifts.push(StateDrift {
                            task_id: id.clone(),
                            legacy_state: l.state.clone(),
                            candidate_state: c.state.clone(),
                            legacy_attempt: l.attempt,
                            candidate_attempt: c.attempt,
                        });
                    }
                } else {
                    if fp_diff {
                        report.fingerprint_mismatches.push(FingerprintMismatch {
                            task_id: id.clone(),
                            legacy_fingerprint: l.fingerprint.clone(),
                            candidate_fingerprint: c.fingerprint.clone(),
                        });
                    }
                    if state_diff {
                        report.state_drifts.push(StateDrift {
                            task_id: id.clone(),
                            legacy_state: l.state.clone(),
                            candidate_state: c.state.clone(),
                            legacy_attempt: l.attempt,
                            candidate_attempt: c.attempt,
                        });
                    }
                }
            }
            (None, None) => {}
        }
    }

    report
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactFrame {
    pub tenant: String,
    pub task_id: String,
    pub credits: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("empty required field `{0}`")]
    EmptyField(&'static str),
    #[error("frame exceeds u32 byte length limit")]
    FrameTooLarge,
    #[error("truncated binary frame")]
    TruncatedFrame,
    #[error("frame length mismatch: declared={declared_body}, actual={actual_remaining}")]
    LengthMismatch {
        declared_body: usize,
        actual_remaining: usize,
    },
    #[error("invalid UTF-8 in field `{0}`")]
    InvalidUtf8(&'static str),
}

pub fn encode_compact_frame(frame: &CompactFrame) -> Result<Vec<u8>, CodecError> {
    let mid = active_mutant();
    if frame.tenant.is_empty() {
        return Err(CodecError::EmptyField("tenant"));
    }
    if frame.task_id.is_empty() {
        return Err(CodecError::EmptyField("task_id"));
    }

    let tenant_bytes = frame.tenant.as_bytes();
    let task_bytes = frame.task_id.as_bytes();

    // Mutant m1: encodes `.chars().count()` instead of UTF-8 byte length for `tenant`!
    let tenant_len_val = if mid == "m1" {
        frame.tenant.chars().count()
    } else {
        tenant_bytes.len()
    };

    let tenant_len = u32::try_from(tenant_len_val).map_err(|_| CodecError::FrameTooLarge)?;
    let task_len = u32::try_from(task_bytes.len()).map_err(|_| CodecError::FrameTooLarge)?;

    let body_usize = 4usize
        .checked_add(tenant_bytes.len())
        .and_then(|n| n.checked_add(4))
        .and_then(|n| n.checked_add(task_bytes.len()))
        .and_then(|n| n.checked_add(8))
        .ok_or(CodecError::FrameTooLarge)?;
    let body_len = u32::try_from(body_usize).map_err(|_| CodecError::FrameTooLarge)?;

    let mut out = Vec::with_capacity(4 + body_usize);
    out.extend_from_slice(&body_len.to_be_bytes());
    out.extend_from_slice(&tenant_len.to_be_bytes());
    out.extend_from_slice(tenant_bytes);
    out.extend_from_slice(&task_len.to_be_bytes());
    out.extend_from_slice(task_bytes);
    out.extend_from_slice(&frame.credits.to_be_bytes());
    Ok(out)
}

pub fn decode_compact_frame(bytes: &[u8]) -> Result<CompactFrame, CodecError> {
    let mid = active_mutant();
    let header_bytes: [u8; 4] = bytes
        .get(0..4)
        .ok_or(CodecError::TruncatedFrame)?
        .try_into()
        .map_err(|_| CodecError::TruncatedFrame)?;
    let declared_body = u32::from_be_bytes(header_bytes) as usize;
    let body = bytes.get(4..).ok_or(CodecError::TruncatedFrame)?;

    if body.len() < declared_body {
        return Err(CodecError::TruncatedFrame);
    }
    if body.len() > declared_body {
        return Err(CodecError::LengthMismatch {
            declared_body,
            actual_remaining: body.len(),
        });
    }

    let t_len_bytes: [u8; 4] = body
        .get(0..4)
        .ok_or(CodecError::TruncatedFrame)?
        .try_into()
        .map_err(|_| CodecError::TruncatedFrame)?;
    let t_len = u32::from_be_bytes(t_len_bytes) as usize;
    let t_end = 4usize
        .checked_add(t_len)
        .ok_or(CodecError::TruncatedFrame)?;
    let tenant_slice = body.get(4..t_end).ok_or(CodecError::TruncatedFrame)?;
    let tenant = std::str::from_utf8(tenant_slice)
        .map_err(|_| CodecError::InvalidUtf8("tenant"))?
        .to_string();
    if tenant.is_empty() {
        return Err(CodecError::EmptyField("tenant"));
    }

    let id_len_end = t_end.checked_add(4).ok_or(CodecError::TruncatedFrame)?;
    let id_len_bytes: [u8; 4] = body
        .get(t_end..id_len_end)
        .ok_or(CodecError::TruncatedFrame)?
        .try_into()
        .map_err(|_| CodecError::TruncatedFrame)?;
    let id_len = u32::from_be_bytes(id_len_bytes) as usize;
    let id_end = id_len_end
        .checked_add(id_len)
        .ok_or(CodecError::TruncatedFrame)?;
    let id_slice = body
        .get(id_len_end..id_end)
        .ok_or(CodecError::TruncatedFrame)?;
    let task_id = std::str::from_utf8(id_slice)
        .map_err(|_| CodecError::InvalidUtf8("task_id"))?
        .to_string();
    if task_id.is_empty() {
        return Err(CodecError::EmptyField("task_id"));
    }

    let tail = body.get(id_end..).ok_or(CodecError::TruncatedFrame)?;
    if tail.len() < 8 {
        return Err(CodecError::TruncatedFrame);
    }
    if tail.len() > 8 {
        return Err(CodecError::LengthMismatch {
            declared_body,
            actual_remaining: tail.len(),
        });
    }

    let credit_bytes: [u8; 8] = tail.try_into().map_err(|_| CodecError::TruncatedFrame)?;
    let raw_credits = i64::from_be_bytes(credit_bytes);
    // Mutant m3: drops sign on negative i64 credits!
    let credits = if mid == "m3" {
        raw_credits.saturating_abs()
    } else {
        raw_credits
    };

    Ok(CompactFrame {
        tenant,
        task_id,
        credits,
    })
}
