//! Task tools retain the supervisor's fence; idempotent calls retry transient
//! 5xx across the daemon budget while single-shot mutations never retry.

use super::*;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskBindingItem, DurableTaskBindingsInput,
    DurableTaskEffectInput, DurableTaskEffectsQuery, DurableTaskFileChange, DurableTaskInputMode,
    DurableTaskInputReceiptInput, DurableTaskInputsQuery,
};
use garde::Validate as _;

const ID: &str = "019f0000-0000-7000-8000-000000000001";

#[tokio::test(start_paused = true)]
async fn input_reads_use_the_supervisor_fence_and_retry_transient_failures() {
    check_attempts(Verb::DurableTaskInputs, 5, async |verbs| {
        let query = DurableTaskInputsQuery {
            fencing_token: 0,
            starting_after: Some(
                af_core::paging::Cursor::Text {
                    value: "7".into(),
                    id: ID.into(),
                }
                .to_string(),
            ),
            after_input_sequence: Some(7),
            limit: 4,
        };
        query.validate().unwrap();
        verbs.durable_task_inputs(query).await.map(drop)
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn bindings_use_the_supervisor_fence_and_retry_transient_failures() {
    check_attempts(Verb::DurableTaskBindings, 5, async |verbs| {
        let bindings = DurableTaskBindingsInput {
            fencing_token: 0,
            source_turn_id: ID.to_owned(),
            operation_id: ID.to_owned(),
            items: vec![DurableTaskBindingItem::Steer {
                durable_task_id: ID.to_owned(),
                text: "use pnpm".to_owned(),
            }],
        };
        bindings.validate().unwrap();
        verbs.durable_task_bindings(bindings).await.map(drop)
    })
    .await;
}

#[tokio::test]
async fn control_uses_the_supervisor_fence_without_retrying_failures() {
    check_attempts(Verb::DurableTaskControl, 1, async |verbs| {
        verbs
            .durable_task_control(ID, af_wire::durable_task::DurableTaskControlAction::Pause)
            .await
            .map(drop)
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn input_receipts_use_the_supervisor_fence_and_retry_transient_failures() {
    check_attempts(Verb::DurableTaskInputReceipt, 5, async |verbs| {
        let receipt = DurableTaskInputReceiptInput {
            fencing_token: 0,
            operation_id: ID.to_owned(),
            source_turn_id: ID.to_owned(),
            item_id: ID.to_owned(),
            durable_task: Some(DecisionDurableTaskVersion {
                durable_task_id: ID.to_owned(),
                generation: 2,
            }),
            mode: DurableTaskInputMode::Answered,
            response_text: Some("Review complete".to_owned()),
        };
        receipt.validate().unwrap();
        verbs.durable_task_input_receipt(receipt).await.map(drop)
    })
    .await;
}

#[tokio::test]
async fn publication_use_the_supervisor_fence_without_retrying_failures() {
    check_attempts(Verb::DurableTaskEffectPublish, 1, async |verbs| {
        let publication = DurableTaskEffectInput {
            operation_id: ID.to_owned(),
            fencing_token: 0,
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: ID.to_owned(),
                generation: 2,
            },
            source_item_id: ID.to_owned(),
            covered_input_sequence: 7,
            expected_head: "a".repeat(40),
            tested_tree: "b".repeat(40),
            changes: vec![DurableTaskFileChange {
                path: "review.txt".to_owned(),
                contents: Some("b2s=".to_owned()),
            }],
        };
        publication.validate().unwrap();
        verbs.durable_task_publish(publication).await.map(drop)
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn effect_pages_use_the_supervisor_fence_and_retry_transient_failures() {
    check_attempts(Verb::DurableTaskEffects, 5, async |verbs| {
        let effects = DurableTaskEffectsQuery {
            fencing_token: 0,
            durable_task_id: ID.to_owned(),
            ordinal_after: 3,
            starting_after: Some("3".to_owned()),
            limit: 1,
        };
        effects.validate().unwrap();
        verbs.durable_task_effects(effects).await.map(drop)
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn effect_read_uses_the_supervisor_fence_and_retry_transient_failures() {
    check_attempts(Verb::DurableTaskEffect, 5, async |verbs| {
        verbs.durable_task_effect(ID).await.map(drop)
    })
    .await;
}

async fn check_attempts(
    verb: Verb,
    unavailable_attempts: usize,
    invoke: impl for<'a> AsyncFn(&FencedVerbs<'a>) -> Result<(), Unanswered>,
) {
    for unavailable in [false, true] {
        let (plane, mut calls) = plane(move |call| {
            Answer::Fail(if unavailable {
                error::unavailable(call.verb, 503)
            } else {
                error::refused(call.verb, 409, Some(error_code::DURABLE_TASK_STALE_STATE))
            })
        });
        let run = Uuid7::parse(RUN_ID).unwrap();
        let host = Host::new();
        let verbs = FencedVerbs::new(
            &plane,
            &run,
            FENCING,
            &host.halt,
            &host.stop,
            &host.decisions,
        );
        let expected = if unavailable {
            Unanswered::Unreachable
        } else {
            Unanswered::Refused(Some(error_code::DURABLE_TASK_STALE_STATE))
        };
        assert_eq!(invoke(&verbs).await, Err(expected));
        let requests = crate::test_support::drain(&mut calls);
        let expected_attempts = if unavailable { unavailable_attempts } else { 1 };
        assert_eq!(requests.len(), expected_attempts);
        let call = requests.first().unwrap();
        assert_eq!(call.verb, verb);
        assert!(call.path.contains(RUN_ID), "{call:?}");
        assert_fence(call);
    }
}

fn assert_fence(call: &crate::client::Call) {
    if let Some(body) = &call.body {
        let body: serde_json::Value = serde_json::from_slice(body).unwrap();
        assert_eq!(
            body.get("fencing_token")
                .and_then(serde_json::Value::as_u64),
            Some(FENCING)
        );
    } else {
        let url = url::Url::parse(&format!("https://daemon.invalid{}", call.path)).unwrap();
        let query: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
        assert_eq!(
            query.get("fencing_token").map(ToString::to_string),
            Some(FENCING.to_string())
        );
    }
}

#[tokio::test]
async fn an_effect_identifier_that_is_not_a_uuid_is_refused_without_a_call() {
    let (plane, mut calls) = plane(|_call| Answer::Fail(error::config("unexpected effect read")));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let host = Host::new();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    assert_eq!(
        verbs.durable_task_effect("not-an-effect").await.err(),
        Some(Unanswered::Refused(Some(
            error_code::INTERNAL_OPERATION_FAILED
        )))
    );
    assert_eq!(
        verbs
            .durable_task_control(
                "not-a-task",
                af_wire::durable_task::DurableTaskControlAction::Pause
            )
            .await
            .err(),
        Some(Unanswered::Refused(Some(
            error_code::INTERNAL_OPERATION_FAILED
        )))
    );
    assert_eq!(crate::test_support::drain(&mut calls).len(), 0);
}
