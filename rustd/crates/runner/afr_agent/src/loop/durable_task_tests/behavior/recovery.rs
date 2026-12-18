//! Behavior at the public root execution boundary.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::recovery_fixture::*;
use super::*;

// Value: protects=a steered answer reaches a restored task before its saved wait can repeat;
// fails_when=the driver ends waiting before reading the accepted input; seam=the real ask tool,
// saved task history, fenced input receipts, and the first resumed provider request.
#[tokio::test]
async fn a_waiting_task_reads_the_answer_handed_to_it_and_resumes() -> crate::Result<()> {
    verify_resumed_answer(false).await
}

#[tokio::test]
async fn a_continuation_answers_the_original_call_in_a_restored_task() -> crate::Result<()> {
    verify_resumed_answer(true).await
}

// Value: protects=a restored task cannot answer its saved question with an unverified steer;
// fails_when=the restore reports the old question again or calls the provider after a receipt mismatch;
// seam=the real ask tool, saved task history, and the fenced receipt returned to the runner.
#[tokio::test]
async fn a_restored_question_stops_when_the_runner_cannot_verify_the_steer() -> crate::Result<()> {
    let ask = afr_tools::catalog::ASK_USER.name();
    let tools = [ask];
    let first = Script::new([vec![
        call(
            "ask-release",
            ask,
            serde_json::json!({"question": "Which release should I check?"}),
        ),
        ended(false),
    ]]);
    let result = execute_with_tools(&first, &receipts(), None, &tools, None).await?;
    let saved = result.recovery.ok_or_else(crate::decision::unavailable)?;

    let mut native = receipts();
    native.inputs = vec![accepted(ITEM, 1)];
    native.wrong_receipt = true;
    let resumed = Script::new([]);
    let result = execute_with_tools(&resumed, &native, Some(&saved), &tools, None).await?;
    assert!(matches!(
        result.result.outcome,
        crate::ResultOutcome::Failed(_)
    ));
    assert!(result.task.is_none());
    assert!(resumed.sent().is_empty());
    let recorded = native.recorded.lock().expect("fixture mutex is unpoisoned");
    assert!(
        matches!(recorded.as_slice(), [receipt] if receipt.mode == DurableTaskInputMode::ApplyHere)
    );
    Ok(())
}

async fn verify_resumed_answer(via_continuation: bool) -> crate::Result<()> {
    let ask = afr_tools::catalog::ASK_USER.name();
    let tools = [ask];
    let call_id = "ask-shipping";
    let answer = "Shipping is 7 credits.";
    let first = Script::new([vec![
        call(
            call_id,
            ask,
            serde_json::json!({"question": "What is the shipping charge?"}),
        ),
        ended(false),
    ]]);
    let result = execute_with_tools(&first, &receipts(), None, &tools, None).await?;
    assert_eq!(result.result.content, "What is the shipping charge?");
    let saved = result.recovery.ok_or_else(crate::decision::unavailable)?;

    let mut native = receipts();
    if !via_continuation {
        let mut input = accepted(ITEM, 1);
        input.accepted_text = answer.to_owned();
        native.inputs = vec![input];
    }
    let resumed = Script::new([vec![say("The order total is 67 credits."), ended(false)]]);
    let result = execute_with_tools(
        &resumed,
        &native,
        Some(&saved),
        &tools,
        via_continuation.then_some(answer),
    )
    .await?;
    let sent = resumed.sent();
    let messages = &sent
        .first()
        .ok_or_else(crate::decision::unavailable)?
        .messages;
    assert!(messages.windows(2).any(|pair| matches!(pair, [
        guffbolt::Message::Assistant { calls, .. },
        guffbolt::Message::ToolResult { call_id: answered, parts },
    ] if calls.iter().any(|call| call.id == call_id)
        && answered == call_id
        && *parts == [guffbolt::Part::text(answer)])));
    assert_eq!(
        result
            .task
            .ok_or_else(crate::decision::unavailable)?
            .covered_input_sequence,
        u64::from(!via_continuation)
    );
    Ok(())
}

#[tokio::test]
async fn every_accepted_input_page_is_applied_and_answered_before_action() -> crate::Result<()> {
    let mut native = receipts();
    native.inputs = vec![accepted(ITEM, 1), accepted(PENDING, 2)];
    let script = Script::new([vec![say("Ready for validation."), ended(false)]]);
    let output = execute(&script, &native, None).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .covered_input_sequence,
        2
    );
    let recorded = native.recorded.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(
        recorded
            .iter()
            .map(|receipt| (receipt.item_id.as_str(), receipt.mode))
            .collect::<Vec<_>>(),
        vec![
            (ITEM, DurableTaskInputMode::ApplyHere),
            (ITEM, DurableTaskInputMode::Answered),
            (PENDING, DurableTaskInputMode::ApplyHere),
            (PENDING, DurableTaskInputMode::Answered)
        ]
    );
    assert!(
        recorded
            .iter()
            .filter(|receipt| receipt.mode == DurableTaskInputMode::Answered)
            .all(|receipt| receipt
                .response_text
                .as_deref()
                .is_some_and(|text| text.contains("incorporated")))
    );
    let sent = script.sent();
    let messages = &sent
        .first()
        .ok_or_else(crate::decision::unavailable)?
        .messages;
    assert_eq!(
        messages
            .iter()
            .filter(|message| matches!(
                message,
                guffbolt::Message::User { parts }
                    if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("accepted_durable_task_input")))
            ))
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn applied_input_is_restored_without_duplicate_application_or_reply() -> crate::Result<()> {
    let mut native = receipts();
    let mut input = accepted(ITEM, 1);
    input.applied = true;
    input.response_text = Some("Already acknowledged".to_owned());
    native.inputs = vec![input];
    let script = Script::new([vec![say("Ready for validation."), ended(false)]]);
    let output = execute(&script, &native, None).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .covered_input_sequence,
        1
    );
    assert!(
        native
            .recorded
            .lock()
            .expect("fixture mutex is unpoisoned")
            .is_empty()
    );
    assert!(script.sent().first().is_some_and(|sent| sent.messages.iter().any(|message| matches!(
        message,
        guffbolt::Message::User { parts }
            if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("Do not remove tests")))
    ))));
    Ok(())
}

#[tokio::test]
async fn skipped_input_sequence_or_wrong_acknowledgement_blocks_actions_and_judgment()
-> crate::Result<()> {
    for (sequence, wrong_receipt) in [(2, false), (1, true)] {
        let mut native = receipts();
        native.inputs = vec![accepted(ITEM, sequence)];
        native.wrong_receipt = wrong_receipt;
        let script = Script::new([]);
        let output = execute(&script, &native, None).await?;
        assert!(output.task.is_none());
        assert!(output.recovery.is_some());
        assert!(script.sent().is_empty());
        assert!(
            native
                .goals
                .requests
                .lock()
                .expect("fixture mutex is unpoisoned")
                .is_empty()
        );
    }
    Ok(())
}

#[tokio::test]
async fn uncertain_effect_is_read_by_original_identity_before_any_new_action() -> crate::Result<()>
{
    for state in [
        DurableTaskEffectState::Prepared,
        DurableTaskEffectState::Issued,
        DurableTaskEffectState::Unknown,
    ] {
        let mut native = receipts();
        let confirmed = publication_fixture::Publisher::receipt();
        let mut previous = confirmed.clone();
        previous.state = state;
        previous.commit = None;
        native.effects = vec![previous];
        native.resolved = Some(confirmed);
        let script = Script::new([vec![say("Awaiting checks."), ended(false)]]);
        let output = execute(&script, &native, None).await?;
        assert_eq!(
            output
                .task
                .ok_or_else(crate::decision::unavailable)?
                .effect_watermark,
            1
        );
        assert_eq!(
            *native.reads.lock().expect("fixture mutex is unpoisoned"),
            vec![ITEM.to_owned()]
        );
        assert!(script.sent().first().is_some_and(|sent| sent.messages.iter().any(|message| matches!(
            message,
            guffbolt::Message::User { parts }
                if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("native_publication_receipt")))
        ))));
    }
    Ok(())
}

#[tokio::test]
async fn unknown_or_mismatched_effect_receipt_blocks_actions_and_completion() -> crate::Result<()> {
    for mutation in ["unknown", "identity", "ordinal", "head", "tree", "commit"] {
        let mut native = receipts();
        let mut previous = publication_fixture::Publisher::receipt();
        previous.state = DurableTaskEffectState::Unknown;
        previous.commit = None;
        let mut resolved = publication_fixture::Publisher::receipt();
        match mutation {
            "unknown" => {
                resolved.state = DurableTaskEffectState::Unknown;
                resolved.commit = None;
            }
            "identity" => resolved.effect_id = PENDING.to_owned(),
            "ordinal" => resolved.ordinal = 2,
            "head" => resolved.expected_head = "e".repeat(40),
            "tree" => resolved.tested_tree = "e".repeat(40),
            _ => resolved.commit = None,
        }
        native.effects = vec![previous];
        native.resolved = Some(resolved);
        let script = Script::new([]);
        let output = execute(&script, &native, None).await?;
        assert!(output.task.is_none());
        assert!(output.recovery.is_some());
        assert!(script.sent().is_empty());
        assert!(
            native
                .goals
                .requests
                .lock()
                .expect("fixture mutex is unpoisoned")
                .is_empty()
        );
        assert_eq!(
            *native.reads.lock().expect("fixture mutex is unpoisoned"),
            vec![ITEM.to_owned()]
        );
    }
    Ok(())
}

/// What a task's first run answered before it was saved.
const SAVED: &str = "The failure is isolated; external checks are pending.";
/// What the resumed run's model answers.
const RESUMED: &str = "Checks are green; the fix holds.";

/// A task saved after a first run that answered [`SAVED`] and waits on checks.
async fn saved_task() -> crate::Result<crate::DurableTaskRecovery> {
    let script = Script::new([vec![say(SAVED), ended(false)]]);
    let first = execute(&script, &receipts(), None).await?;
    first.recovery.ok_or_else(crate::decision::unavailable)
}

/// The answer each goal check `native` was asked to judge, in order. A check
/// that judged the resumed model's answer ran after that model call.
fn judged(native: &Receipts) -> Vec<serde_json::Value> {
    native
        .goals
        .requests
        .lock()
        .expect("fixture mutex is unpoisoned")
        .iter()
        .map(|request| request.evidence.get("answer").cloned().unwrap_or_default())
        .collect()
}

// Value: protects=a resumed task acts on a person's new input before any goal
// check; fails_when=a recovered run is judged before its first model call;
// seam=the root loop's step before each model call.
#[tokio::test]
async fn a_resumed_run_calls_the_model_before_any_goal_check() -> crate::Result<()> {
    let recovered = saved_task().await?;
    let mut native = receipts();
    native.inputs = vec![accepted(ITEM, 1)];
    let script = Script::new([vec![say(RESUMED), ended(false)]]);
    let output = execute(&script, &native, Some(&recovered)).await?;
    let sent = script.sent();
    let first = sent.first().ok_or_else(crate::decision::unavailable)?;
    assert!(first.messages.iter().any(|message| matches!(
        message,
        guffbolt::Message::User { parts }
            if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("Preserve the existing tests")))
    )));
    assert_eq!(judged(&native), vec![serde_json::json!(RESUMED)]);
    assert_eq!(output.result.content, RESUMED);
    Ok(())
}

// Value: protects=a run a failing check woke works before it is judged again;
// fails_when=a recovered run with no input is judged on its saved history
// alone; seam=the root loop's step before each model call.
#[tokio::test]
async fn a_check_woken_run_calls_the_model_before_any_goal_check() -> crate::Result<()> {
    let recovered = saved_task().await?;
    let native = receipts();
    let script = Script::new([vec![say(RESUMED), ended(false)]]);
    let output = execute(&script, &native, Some(&recovered)).await?;
    let sent = script.sent();
    assert_eq!(sent.len(), 1);
    let first = sent.first().ok_or_else(crate::decision::unavailable)?;
    assert!(first.messages.iter().any(|message| matches!(message,
        guffbolt::Message::Assistant { text, .. } if text == SAVED)));
    assert_eq!(judged(&native), vec![serde_json::json!(RESUMED)]);
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Waiting
    );
    assert_eq!(output.result.content, RESUMED);
    assert!(output.recovery.is_some());
    Ok(())
}

// Dimension 6.1 — a task reads the fleet's written input text alone and never
// the original user message from the source turn.
#[tokio::test]
async fn a_task_reads_the_text_the_fleet_wrote() -> crate::Result<()> {
    let mut native = receipts();
    native.goals.inputs.current_message = Some("tell the lint task to use pnpm".to_owned());
    let mut steered = accepted(ITEM, 1);
    steered.accepted_text = "use pnpm, not npm".to_owned();
    steered.interpretation = String::new();
    native.inputs = vec![steered];
    let script = Script::new([vec![say("Switched to pnpm."), ended(false)]]);
    let _output = execute(&script, &native, None).await?;
    let sent = script.sent();
    let first = sent.first().ok_or_else(crate::decision::unavailable)?;
    let user_texts: Vec<&str> = first
        .messages
        .iter()
        .filter_map(|message| match message {
            guffbolt::Message::User { parts } => parts.iter().find_map(guffbolt::Part::as_text),
            _ => None,
        })
        .collect();
    assert!(
        user_texts
            .iter()
            .any(|text| text.contains("use pnpm, not npm")),
        "task request must carry the fleet-written text: {user_texts:?}"
    );
    assert!(
        user_texts
            .iter()
            .all(|text| !text.contains("tell the lint task")),
        "task request must never carry the raw source message: {user_texts:?}"
    );
    Ok(())
}
