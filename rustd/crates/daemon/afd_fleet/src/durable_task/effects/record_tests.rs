//! Unit tests for `effects::record::refuse_issued` disposition error propagation.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_turns::Turns;

use super::super::row::Effect;
use super::refuse_issued;
use crate::durable_task::{DurableTaskDependencies, DurableTasks};
use crate::run::test_dead;

fn sample_id(n: u16) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{n:012x}")).expect("uuid")
}

#[tokio::test]
async fn refuse_issued_propagates_unreachable_db_error() {
    let plane = test_dead::plane();
    let turns = Turns::new(
        afd_db::test_util::unreachable_db(),
        plane.runs.streams(),
        Entropy::new(),
    );
    let tasks = DurableTasks::new(
        plane.runs.clone(),
        turns,
        DurableTaskDependencies::from(&plane),
    );
    let effect = Effect {
        id: sample_id(1),
        durable_task_id: sample_id(2),
        fleet_id: sample_id(3),
        workspace_id: sample_id(4),
        durable_task_generation: 1,
        stop_generation: 0,
        ordinal: 1,
        expected_head: "a".repeat(40),
        tested_tree: "b".repeat(40),
        request_digest: "c".repeat(64),
        target: None,
        state: "issued".to_owned(),
        commit_oid: None,
        created_at: jiff_sqlx::Timestamp::from(jiff::Timestamp::UNIX_EPOCH),
    };
    assert!(refuse_issued(&tasks, &effect).await.is_err());
}
