//! Unit tests for empty-page and malformed-row decoding of [`PageItemRow`] and [`PageTurnRow`].

use af_core::id::Uuid7;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::{PageItemRow, PageTurnRow};

fn sample_id() -> Uuid7 {
    Uuid7::parse("019f0000-0000-7000-8000-000000000001").unwrap_or_else(|_| unreachable!())
}

fn empty_item_row() -> PageItemRow {
    PageItemRow {
        total: 0,
        id: None,
        durable_tasks_enabled: None,
        decision_model_id: None,
        tenant_id: None,
        host_id: None,
        sandbox_tier: None,
        status: None,
        cordon_reason: None,
        cordoned_at: None,
        labels: None,
        last_seen_at: None,
        created_at: None,
        checked_at: Timestamp::constant(1_760_000_000, 0).to_sqlx(),
        live_run: None,
        network_policy: None,
        registry_allowlist: None,
        worker_count: None,
        capability_report: None,
        degraded_reason: None,
        host_cpu_count: None,
        host_memory_bytes: None,
        host_free_disk_bytes: None,
    }
}

#[test]
fn page_item_row_decodes_empty_and_rejects_missing_required_columns() {
    assert!(matches!(empty_item_row().into_item(), Ok(None)));

    let mut malformed = empty_item_row();
    malformed.id = Some(sample_id());
    assert!(malformed.into_item().err().is_some());
}

#[test]
fn page_turn_row_decodes_empty_and_rejects_missing_required_columns() {
    let empty = PageTurnRow {
        total: 0,
        id: None,
        runner_id: None,
        event_type: None,
        created_at: None,
        metadata: None,
    };
    assert!(matches!(empty.into_turn(), Ok(None)));

    let malformed = PageTurnRow {
        total: 1,
        id: Some(sample_id()),
        runner_id: None,
        event_type: None,
        created_at: None,
        metadata: None,
    };
    assert!(malformed.into_turn().err().is_some());
}
