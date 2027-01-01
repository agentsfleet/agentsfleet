//! Behavior at the public root execution boundary: `propose_change` over a
//! real checkout, from the model's call to what the daemon is sent and what
//! the goal check reads.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use std::time::Duration;

use super::publication_fixture::*;
use super::publication_guards::{execute, publication_call, refusal};
use super::*;
use crate::fixture::Checkout;
use afr_tools::sandbox::ScriptedGuest;

/// The one call a run makes, validating with `command`.
fn validating(command: &[&str]) -> Script {
    let arguments = serde_json::json!({ "validation": command });
    Script::new([vec![
        call("publish", "propose_change", arguments),
        ended(false),
    ]])
}

/// Runs the script over `checkout`, as the publisher's task.
async fn proposed(
    script: &Script,
    native: &Publisher,
    checkout: &Checkout,
) -> crate::Result<crate::RunOutput> {
    let inputs = native.goals.inputs.clone();
    execute(script, native, inputs, &checkout.agent).await
}

#[tokio::test]
async fn validated_unchanged_candidate_publishes_only_native_target_and_reconciles_receipt()
-> crate::Result<()> {
    let (checkout, native) = repaired().await;
    let script = Script::new([vec![publication_call(), ended(false)]]);

    let output = proposed(&script, &native, &checkout).await?;

    checkout.git(&["add", "src"]);
    let tree = checkout.git(&["write-tree"]);
    let requests = native
        .published
        .lock()
        .expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 1);
    let request = requests.first().ok_or_else(crate::decision::unavailable)?;
    assert_eq!(request.expected_head, "a".repeat(40));
    assert_eq!(request.tested_tree, tree);
    assert_eq!(request.source_item_id, ITEM);
    assert_eq!(request.durable_task.durable_task_id, SOURCE);
    assert_eq!(
        request.changes,
        vec![DurableTaskFileChange {
            path: "src/lib.rs".to_owned(),
            contents: Some("cmVwYWlyCg==".to_owned())
        }]
    );
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.effect_watermark, 1);
    assert_eq!(report.disposition, DurableTaskDisposition::Waiting);
    assert_evidence(&native, "checks passed")?;
    assert_evidence(&native, "native_publication_receipt")?;
    assert!(
        script
            .sent()
            .first()
            .is_some_and(|sent| sent.tools.iter().any(|tool| tool == "propose_change"))
    );
    Ok(())
}

// Value: protects=a test command of any length, given an hour, still
// publishes; fails_when=its arguments or its seconds are counted; seam=the
// call's own arguments and the command the sandbox starts.
#[tokio::test]
async fn a_validation_command_of_forty_arguments_and_an_hour_publishes() -> crate::Result<()> {
    let (checkout, native) = repaired().await;
    let mut command = vec!["sh", "-c", "echo $# arguments", "sh"];
    command.resize(44, "each");
    let arguments = serde_json::json!({ "validation": command, "timeout_seconds": 3600 });
    let script = Script::new([vec![
        call("publish", "propose_change", arguments),
        ended(false),
    ]]);

    proposed(&script, &native, &checkout).await?;

    assert_eq!(native.published.lock().expect("unpoisoned").len(), 1);
    assert_evidence(&native, "40 arguments")
}

// Value: protects=nothing is published that was not validated as it stands;
// seam=the call over a checkout with no change, a command that fails and one
// that edits what it checks, each told in a sentence of its own.
#[tokio::test]
async fn a_change_missing_unproved_or_edited_by_its_own_check_is_never_published()
-> crate::Result<()> {
    for (repair, command, expected) in [
        (
            false,
            ["sh", "-c", "exit 0"],
            "There are no local changes to publish.",
        ),
        (
            true,
            ["sh", "-c", "echo assertion failed; exit 3"],
            "Validation failed, so nothing was published. Process exited with code 3.\\\\nassertion failed",
        ),
        (
            true,
            ["sh", "-c", "echo more >>src/lib.rs"],
            "Validation changed the files it was checking, so nothing was published.",
        ),
    ] {
        let checkout = Checkout::start().await;
        if repair {
            checkout.write("src/lib.rs", b"repair\n");
        }
        let native = publisher_of(&checkout);

        let output = proposed(&validating(&command), &native, &checkout).await?;

        refusal(&native, output, &expected.replace("\\\\n", "\\n"))?;
    }
    Ok(())
}

// Value: protects=the fleet reads which file stands in the way, and why;
// fails_when=a refusal says only that something is unsupported; seam=the
// evidence the model and the goal check read.
#[tokio::test]
async fn a_refused_change_names_its_file_to_the_fleet() -> crate::Result<()> {
    let (checkout, native) = repaired().await;
    checkout.executable("ordinary.txt");

    let output = proposed(&validating(&["true"]), &native, &checkout).await?;

    refusal(
        &native,
        output,
        "The change could not be published: \\\"ordinary.txt\\\" is an executable file",
    )
}

// Value: protects=a change that fits as files but not as a message is refused
// by its size and never sent; seam=the whole request's encoded length, whose
// paths and quotes the files alone do not count.
#[tokio::test]
async fn a_change_only_its_envelope_makes_too_long_is_refused_by_size() -> crate::Result<()> {
    let checkout = Checkout::start().await;
    let largest = af_wire::protocol::MESSAGE_BYTES_MAX / 4 * 3 - 1024;
    checkout.write("large.bin", &vec![b'x'; largest]);
    for number in 0..40 {
        checkout.write(&format!("{}{number:02}", "n".repeat(200)), b"");
    }
    let native = publisher_of(&checkout);

    let output = proposed(&validating(&["true"]), &native, &checkout).await?;

    refusal(
        &native,
        output,
        "The change could not be published: the change is 33 MiB once encoded, and one publication carries at most 32 MiB.",
    )
}

// Value: protects=a call made once the run's work is over says so, and starts
// no command the hand-off would cut; seam=a slice whose working time an
// earlier command in the same step used up.
#[tokio::test]
async fn a_publication_after_the_working_time_starts_no_validation() -> crate::Result<()> {
    let (checkout, mut native) = repaired().await;
    let work = Duration::from_secs(3);
    native.goals.inputs.execution_deadline = Some(af_core::clock::after(
        af_core::clock::now(),
        work + DECISION_TIME + HANDOFF_TIME,
    ));
    let wait = serde_json::json!({"command_line": "sleep 4", "wait_ms_before_async": 10_000});
    let mark = checkout.outside("validated");
    let validation = serde_json::json!({"validation": ["touch", mark]});
    let script = Script::new([vec![
        call("wait", "run_command", wait),
        call("publish", "propose_change", validation),
        ended(false),
    ]]);

    let output = proposed(&script, &native, &checkout).await?;

    assert!(!mark.exists(), "the validation command ran");
    refusal(
        &native,
        output,
        "This run's working time is over, so validation did not start and nothing was published.",
    )
}

#[tokio::test]
async fn invalid_publication_arguments_or_absent_workspace_refuse_before_spawn() -> crate::Result<()>
{
    for (arguments, expected) in invalid_calls() {
        let native = publisher();
        let script = Script::new([vec![
            call("publish", "propose_change", arguments),
            ended(false),
        ]]);
        let output = publish(
            &script,
            &native,
            &afr_guest_client::AgentSlot::unavailable(afr_guest_client::Unavailable::NoSandbox),
        )
        .await?;
        refusal(&native, output, expected)?;
    }
    Ok(())
}

#[tokio::test]
async fn api_only_durable_task_cannot_publish_even_when_model_invents_the_tool_call()
-> crate::Result<()> {
    let mut native = publisher();
    if let Some(task) = native.goals.inputs.current_durable_task.as_mut() {
        task.target = DurableTaskTarget::ApiOnly;
    }
    let script = validating(&["make"]);
    let agent = ScriptedGuest::new([]);
    let output = publish(
        &script,
        &native,
        &afr_guest_client::AgentSlot::ready(&agent),
    )
    .await?;
    assert_eq!(agent.spawned().len(), 0);
    assert!(
        script
            .sent()
            .first()
            .is_some_and(|request| request.tools.iter().all(|name| name != "propose_change"))
    );
    refusal(&native, output, "Publication is unavailable for this task")
}

fn invalid_calls() -> Vec<(serde_json::Value, &'static str)> {
    let shape = "Provide `validation` as a list of texts";
    let bounds = "`validation` needs a program and no empty argument";
    vec![
        (serde_json::json!({"validation":[]}), bounds),
        (serde_json::json!({"validation":["make",""]}), bounds),
        (
            serde_json::json!({"validation":["make"],"timeout_seconds":0}),
            bounds,
        ),
        (
            serde_json::json!({"validation":["make"],"repository":"other/project"}),
            shape,
        ),
        (serde_json::json!({"validation":"make"}), shape),
        (
            serde_json::json!({"validation":["make"],"timeout_seconds":30}),
            "requires the task workspace",
        ),
    ]
}

fn assert_evidence(native: &Publisher, expected: &str) -> crate::Result<()> {
    let requests = native
        .goals
        .requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let evidence = requests
        .first()
        .ok_or_else(crate::decision::unavailable)?
        .evidence
        .to_string();
    assert!(evidence.contains(expected), "{evidence}");
    Ok(())
}

// Value: protects=a confirmed publication resets DT12's repeat streak and its
// silent after_group check does not double-count before on_answer delivers
// CONTINUE; fails_when=either after_group counts unmet or confirmed effect
// omits unmet_streak.reset(); seam=CONTINUE -> propose_change -> CONTINUE -> DONE.
#[tokio::test]
async fn publication_continue_and_confirmed_effect_reset_unmet_streak() -> crate::Result<()> {
    let (checkout, mut native) = repaired().await;
    native.goals.replies = Mutex::new(
        [
            evaluation("CONTINUE", Some(1.0), 0.0),
            evaluation("CONTINUE", Some(1.0), 0.0),
            evaluation("CONTINUE", Some(1.0), 0.0),
            evaluation("DONE", Some(1.0), 1.0),
        ]
        .into_iter()
        .collect(),
    );
    let script = Script::new([
        vec![say("Still preparing fix."), ended(false)],
        vec![publication_call(), ended(false)],
        vec![say("Published fix."), ended(false)],
        vec![say("Verified checks."), ended(false)],
    ]);
    let output = proposed(&script, &native, &checkout).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    assert_eq!(script.sent().len(), 4);
    Ok(())
}
