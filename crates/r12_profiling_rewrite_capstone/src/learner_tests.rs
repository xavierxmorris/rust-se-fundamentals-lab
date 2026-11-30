use std::io::Cursor;

use crate::drill_a_core::*;

#[test]
fn smoke_rejects_zero_max_per_tenant_limit() {
    let cursor = Cursor::new(b"" as &[u8]);
    assert!(matches!(
        stream_audit_summary(cursor, 0, 10),
        Err(AuditError::InvalidLimits)
    ));
}

#[test]
fn smoke_recorder_starts_empty() {
    let recorder = SpanRecorder::new();
    assert!(recorder.snapshot().is_empty());
}
