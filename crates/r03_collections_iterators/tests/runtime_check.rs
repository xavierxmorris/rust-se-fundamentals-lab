//! Gate 5 latency scaling (< 150ms for 10,000 tasks) & lazy iterator checks for `r03_collections_iterators`.
//! DO NOT MODIFY THIS FILE.

use std::path::PathBuf;
use std::time::Instant;

use r03_collections_iterators::drill_a_core::{FairPriorityQueue, ScheduledItem};
use r03_collections_iterators::drill_b_ai_rewrite::{TaskCandidate, schedule_batch};

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

fn stage_src_dir() -> PathBuf {
    std::env::var("TASKLEDGER_STAGE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"))
}

fn strip_comments(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn drain_fair_is_genuinely_lazy_under_early_take() {
    let mut queue = FairPriorityQueue::with_capacity(5_000);
    for idx in 0..5_000_u64 {
        queue.push(ScheduledItem {
            task_id: format!("task-{idx:05}"),
            tenant: format!("tenant-{}", idx % 7),
            priority: (idx % 100) as i32,
            seq: idx,
        });
    }
    assert_eq!(queue.len(), 5_000);
    assert_eq!(queue.pop_operations(), 0);

    // Taking only 3 items with max_per_tenant = 1 must NOT drain or sort all 5,000 items!
    let top_three: Vec<ScheduledItem> = queue.drain_fair(1).take(3).collect();
    assert_eq!(top_three.len(), 3);
    assert_eq!(
        queue.len(),
        4_997,
        "remaining 4,997 items (including any skipped items) must stay in queue"
    );
    assert!(
        queue.pop_operations() <= 15,
        "lazy DrainFair took {} heap pops for `.take(3)`; must not eagerly drain the whole heap!",
        queue.pop_operations()
    );
}

#[test]
fn schedule_batch_scales_sub_150ms_for_10k_tasks_without_quadratic_remove() {
    let path = stage_src_dir().join("drill_b_ai_rewrite.rs");
    let code = strip_comments(&std::fs::read_to_string(&path).expect("read drill_b_ai_rewrite.rs"));

    assert!(
        !code.contains(".remove("),
        "eliminate O(n^2) `Vec::remove` from drill_b_ai_rewrite.rs"
    );
    let clones = code.matches(".clone()").count();
    assert!(
        clones <= 2,
        "drill_b_ai_rewrite.rs uses {clones} `.clone()` calls; keep <= 2"
    );

    let candidates: Vec<TaskCandidate> = (0..10_000_i64)
        .map(|i| TaskCandidate {
            task_id: format!("job-{i:05}"),
            tenant: format!("tenant-{}", i % 25),
            priority: (i * 37) % 500,
            seq: i,
        })
        .collect();

    let start = Instant::now();
    let out = schedule_batch(10, 200, &candidates).expect("10k batch schedule");
    let elapsed = start.elapsed();

    assert_eq!(out.selected.len(), 200);
    assert_eq!(out.deferred.len(), 9_800);
    let budget_ms: u128 = if cfg!(debug_assertions) { 750 } else { 150 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "10,000-task schedule_batch took {}ms (budget < {budget_ms}ms)",
        elapsed.as_millis()
    );
}
