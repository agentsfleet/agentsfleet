//! Settled-report scrubber reuse, zero-secret folding, and empty-report short-circuit proofs.

use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window as Counted};
use serde_json::{Value, json};

use super::{
    HOSTLESS_SECRET_VALUE, MCP_SECRET_VALUE, SOLO_VAULT_LIST_SQL, WS_SECRET_VALUE,
    assert_masked_ingest_payload, assert_no_ingest_input_queries,
    assert_single_folded_scrubber_build, folded_scrubber_metadata_calls, plane_with_hybrid_memory,
    seed_scrubber_secrets, set_publish_grant, solo_mcp_list_calls, take_ingest_payload,
};
use crate::report_seed::{Held, held_turn};
use crate::rows::Row;
use crate::seed::ACTOR;
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

async fn assert_committed_answer_and_payload_scrubbed(held: &Held) {
    let answer = held
        .fixtures
        .text(Row::Event(&held.fleet, &held.turn_id), "answer_text")
        .await
        .expect("committed answer_text");
    assert!(answer.contains("Resolved outage using"));
    assert!(!answer.contains(WS_SECRET_VALUE));
    assert!(!answer.contains(HOSTLESS_SECRET_VALUE));
    assert!(!answer.contains(MCP_SECRET_VALUE));
    let payload = take_ingest_payload(held)
        .await
        .expect("settled turn enqueued for memory ingest");
    assert_masked_ingest_payload(&payload);
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(false));
}

#[tokio::test]
async fn settled_report_reuses_workspace_scrubber_for_memory_ingest() {
    let prompt_json = json!({
        "message": format!(
            "Investigate outage with {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
        )
    })
    .to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    seed_scrubber_secrets(&held).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let plane = plane_with_hybrid_memory(&held);
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = format!(
        "Resolved outage using {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
    )
    .into();

    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("the report settles");
    let ran = window.close().await;

    assert_single_folded_scrubber_build(&ran);
    assert_eq!(
        ran.total(),
        9,
        "folded scrubber + projected ingest inputs drop report_with with secrets from 12 -> 9 SQL: {:?}",
        ran.statements()
    );
    assert_committed_answer_and_payload_scrubbed(&held).await;

    owner.close().await;
    held.fixtures.cleanup().await;
}

fn assert_zero_secret_budget(ran: &Ran, acquires: u64) {
    assert_eq!(
        folded_scrubber_metadata_calls(ran),
        1,
        "zero-secret workspace must run 1 folded scrubber query (down from 2): {:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing(SOLO_VAULT_LIST_SQL), 0);
    assert_eq!(solo_mcp_list_calls(ran), 0);
    assert_no_ingest_input_queries(ran);
    assert_eq!(
        ran.total(),
        6,
        "zero-secret processed report with hybrid memory drops 9 -> 6 SQL: {:?}",
        ran.statements()
    );
    assert_eq!(
        acquires, 4,
        "zero-secret processed report with hybrid memory drops 7 -> 4 pool acquires"
    );
}

#[tokio::test]
async fn zero_secret_processed_report_folds_scrubber_and_projects_ingest_inputs() {
    let prompt_json = json!({ "message": "Summarize deployment status" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    set_publish_grant(&held, true).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let plane = plane_with_hybrid_memory(&held);
    let kept = held
        .runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("load run")
        .expect("active run");
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "All services healthy.".into();

    let acquires_before = held.fixtures.database.acquires();
    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            Some(kept),
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("report settles");
    let ran = window.close().await;
    let acquires = held.fixtures.database.acquires() - acquires_before;

    assert_zero_secret_budget(&ran, acquires);
    let payload = take_ingest_payload(&held)
        .await
        .expect("enqueued memory ingest payload");
    assert_eq!(
        payload.get("user_message").and_then(Value::as_str),
        Some("Summarize deployment status")
    );
    assert_eq!(
        payload.get("assistant_message").and_then(Value::as_str),
        Some("All services healthy.")
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));

    owner.close().await;
    held.fixtures.cleanup().await;
}

fn assert_empty_report_zero_scrubber_budget(ran: &Ran, acquires: u64) {
    assert_eq!(
        folded_scrubber_metadata_calls(ran),
        0,
        "empty report without notice must run 0 scrubber queries: {:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing("FROM vault.secrets"), 0);
    assert_eq!(ran.calls_containing("FROM app.mcp_servers"), 0);
    assert_eq!(
        ran.total(),
        2,
        "empty report drops 4 -> 2 SQL (price read + commit_report): {:?}",
        ran.statements()
    );
    assert_eq!(
        acquires, 2,
        "empty report drops 4 -> 2 pool acquires (zero scrubber checkouts)"
    );
}

#[tokio::test]
async fn empty_report_without_notice_runs_zero_scrubber_queries() {
    let prompt_json = json!({ "message": "Run background check" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let plane = held.fixtures.plane();
    let kept = held
        .runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("load run")
        .expect("active run");
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "".into();
    request.failure_detail = "".into();

    let acquires_before = held.fixtures.database.acquires();
    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            Some(kept),
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("empty report settles");
    let ran = window.close().await;
    let acquires = held.fixtures.database.acquires() - acquires_before;

    assert_empty_report_zero_scrubber_budget(&ran, acquires);

    owner.close().await;
    held.fixtures.cleanup().await;
}
