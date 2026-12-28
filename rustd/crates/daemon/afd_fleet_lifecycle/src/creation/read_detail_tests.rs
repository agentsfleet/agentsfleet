#![expect(
    clippy::expect_used,
    reason = "unit tests fail loudly on fixture setup"
)]

use af_core::{error_code, id::Uuid7};
use af_wire::trigger_verb::TriggerKind;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::{DetailRow, KIND_FLEET, KIND_REPOSITORY, KIND_RESTRICTION, KIND_TRIGGER, decode};

fn id(n: u8) -> Uuid7 {
    Uuid7::parse(&format!("01900000-0000-7000-8000-00000000000{n}")).expect("fixed uuid")
}

fn blank(kind: &str) -> DetailRow {
    DetailRow {
        row_kind: kind.to_owned(),
        fleet_id: None,
        fleet_name: None,
        fleet_status: None,
        tenant_model_id: None,
        reasoning_effort: None,
        http_egress: None,
        package_domains: None,
        resource_version: None,
        fleet_created_at: None,
        fleet_updated_at: None,
        memory_reads_workspace: None,
        memory_publishes_workspace: None,
        events_processed: None,
        budget_used_nanos: None,
        pending_approvals: None,
        item_id: None,
        item_created_at: None,
        trigger_type: None,
        trigger_source: None,
        trigger_events: None,
        trigger_repositories: None,
        verifier_scheme: None,
        verifier_header: None,
        secret_name: None,
        channel: None,
        resource_namespace: None,
        resource_name: None,
        pending_gate_id: None,
        repo_provider: None,
        repo_repository: None,
        repo_base_branch: None,
    }
}

fn fleet_row() -> DetailRow {
    let ts = Timestamp::UNIX_EPOCH.to_sqlx();
    DetailRow {
        fleet_id: Some(id(1)),
        fleet_name: Some("alpha".to_owned()),
        fleet_status: Some("active".to_owned()),
        tenant_model_id: Some(id(2)),
        reasoning_effort: Some("high".into()),
        http_egress: Some("restricted".to_owned()),
        package_domains: Some(true),
        resource_version: Some(3),
        fleet_created_at: Some(ts),
        fleet_updated_at: Some(ts),
        memory_reads_workspace: Some(true),
        memory_publishes_workspace: Some(false),
        events_processed: Some(9),
        budget_used_nanos: Some(1234),
        pending_approvals: Some(1),
        ..blank(KIND_FLEET)
    }
}

#[test]
fn decode_assembles_fleet_triggers_restrictions_and_repositories() {
    let ts = Timestamp::UNIX_EPOCH.to_sqlx();
    let trigger = DetailRow {
        item_id: Some(id(3)),
        item_created_at: Some(ts),
        trigger_type: Some("webhook".to_owned()),
        trigger_source: Some("linear".to_owned()),
        trigger_events: Some(vec!["Issue".to_owned()]),
        ..blank(KIND_TRIGGER)
    };
    let restriction = DetailRow {
        item_id: Some(id(4)),
        item_created_at: Some(ts),
        resource_namespace: Some("vault".to_owned()),
        resource_name: Some("github".to_owned()),
        pending_gate_id: Some(id(5)),
        ..blank(KIND_RESTRICTION)
    };
    let repository = DetailRow {
        item_id: Some(id(6)),
        item_created_at: Some(ts),
        repo_provider: Some("github".to_owned()),
        repo_repository: Some("acme/widget".to_owned()),
        repo_base_branch: Some("main".to_owned()),
        ..blank(KIND_REPOSITORY)
    };

    let detail = decode(vec![fleet_row(), trigger, restriction, repository]).expect("decodes");
    assert_eq!(detail.fleet.id, id(1));
    assert_eq!(detail.fleet.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(detail.triggers.len(), 1);
    assert_eq!(
        detail.triggers.first().expect("trigger").trigger_type,
        TriggerKind::Webhook
    );
    assert_eq!(detail.access_restrictions.len(), 1);
    assert_eq!(
        detail
            .access_restrictions
            .first()
            .expect("restriction")
            .pending_gate_id
            .as_deref(),
        Some(id(5).as_str())
    );
    assert_eq!(detail.repositories.len(), 1);
    assert_eq!(
        detail
            .repositories
            .first()
            .expect("repo")
            .base_branch
            .as_deref(),
        Some("main")
    );
}

#[test]
fn decode_refuses_empty_rows_unknown_kind_bad_trigger_kind_and_missing_columns() {
    let empty = decode(Vec::new()).err().expect("empty rows are not found");
    assert_eq!(empty.code(), error_code::AGENTSFLEET_NOT_FOUND);

    let unknown_kind = decode(vec![blank("mystery")])
        .err()
        .expect("unknown row kind fails");
    assert_eq!(unknown_kind.code(), error_code::INTERNAL_DB_QUERY);

    let bad_trigger = decode(vec![
        fleet_row(),
        DetailRow {
            item_id: Some(id(3)),
            item_created_at: Some(Timestamp::UNIX_EPOCH.to_sqlx()),
            trigger_type: Some("unknown_trigger".to_owned()),
            trigger_source: Some("src".to_owned()),
            ..blank(KIND_TRIGGER)
        },
    ])
    .err()
    .expect("unknown trigger kind fails");
    assert_eq!(bad_trigger.code(), error_code::INTERNAL_DB_QUERY);

    let missing_col = decode(vec![blank(KIND_FLEET)])
        .err()
        .expect("missing required column fails");
    assert_eq!(missing_col.code(), error_code::INTERNAL_DB_QUERY);
}
