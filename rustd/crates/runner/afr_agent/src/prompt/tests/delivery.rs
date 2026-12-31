//! Delivery context follows the event and its source on the current turn.
use super::{offering, prompt};
use af_wire::turn::TurnKind;
use afr_tools::catalog::GIT;

// Value: protects=scheduled or idle-resumed turns running in a fresh unparked
// sandbox are explicitly told /workspace starts empty; fails_when=fresh_sandbox
// notice is omitted on cold cron/history turns or leaked onto warm parked turns;
// why_new=prior environment tests only covered empty-history first chat turns;
// seam=Prompt::new on Cron and resumed-park sandbox payloads.
#[test]
fn fresh_sandbox_notice_appears_on_cold_cron_and_not_when_park_resumed() {
    let marker = "A fresh sandbox was mounted for this turn; /workspace starts empty";
    let mut cold_cron = offering(GIT.name());
    cold_cron.event.event_type = TurnKind::Cron;
    cold_cron.resume_park = false;
    cold_cron.event.actor = "cron:scheduled".into();
    assert!(
        prompt(&cold_cron)
            .instructions
            .contains("This schedule was triggered")
    );
    assert!(
        !prompt(&cold_cron)
            .instructions
            .contains("The timer has fired")
    );
    cold_cron.event.actor = "timer:elapsed".into();
    assert!(prompt(&cold_cron).instructions.contains(marker));
    assert!(
        prompt(&cold_cron)
            .instructions
            .contains("The timer has fired")
    );

    let mut warm_cron = cold_cron;
    warm_cron.resume_park = true;
    assert!(!prompt(&warm_cron).instructions.contains(marker));
    assert!(
        prompt(&warm_cron)
            .instructions
            .contains("Command sessions end with this run")
    );
    warm_cron.event.event_type = TurnKind::SubagentMsg;
    let receipt = prompt(&warm_cron);
    assert!(receipt.instructions.contains("Your own lane is"));
    assert!(!receipt.instructions.contains("The timer has fired"));
}

#[test]
fn current_and_historical_receipts_attribute_results_to_the_same_sender() {
    let mut run = offering(GIT.name());
    run.event.event_type = TurnKind::SubagentMsg;
    let actor = "subagent:019f0000-0000-7000-8000-000000000001";
    run.event.actor = actor.into();
    let receipt = prompt(&run);
    let lane = "Sender lane 019f0000-0000-7000-8000-000000000001";
    assert!(receipt.message.contains(lane));
    let mut previous = super::super::Turn {
        sequence: 1,
        actor: actor.into(),
        event_type: Some(TurnKind::SubagentMsg),
        message: "done".into(),
        uploads: Vec::new(),
        calls: Vec::new(),
        answer: "received".into(),
        task: None,
    };
    assert!(super::super::earlier_message(&previous).contains(lane));
    previous.actor = "subagent:fake".into();
    assert!(!super::super::earlier_message(&previous).contains("Sender lane"));
}

// Value: protects=self-messages reaching both parent and child with accurate
// provenance; fails_when=a peer looks like self or a child is labelled root;
// why_new=attribution alone lacks the recipient's role; seam=Prompt::new.
#[test]
fn a_note_to_self_identifies_the_recipient_without_changing_the_message() {
    let mut run = offering(GIT.name());
    let root = "019f0000-0000-7000-8000-000000000001";
    let child = "019f0000-0000-7000-8000-000000000002";
    run.event.event_type = TurnKind::SubagentMsg;
    run.event.fleet_id = root.into();
    run.event.actor = format!("subagent:{root}").into();
    run.event.request_json = r#"{"message":"Forward this to the parent"}"#.into();
    let note = prompt(&run);
    let marker = "This message came from your own lane.";
    assert!(note.instructions.contains(marker));
    assert!(note.instructions.contains(&format!("{root} (root)")));
    assert!(note.message.ends_with("Forward this to the parent"));
    run.subagent = Some(af_wire::subagent_verb::SubagentContext {
        lane_id: child.into(),
        parent_lane_id: root.into(),
        role: "Checker".into(),
        workspace_mode: af_wire::subagent_verb::WorkspaceMode::Inherit,
        system_prompt: None,
        parent_checkpoint_id: None,
        share_branch: None,
    });
    assert!(!prompt(&run).instructions.contains(marker));
    run.event.actor = format!("subagent:{child}").into();
    let received = prompt(&run);
    assert!(received.instructions.contains(marker));
    assert!(received.instructions.contains(&format!("{child} (child)")));
    assert!(
        received
            .instructions
            .contains(&format!("parent_lane_id: {root}"))
    );
    assert!(received.message.ends_with("Forward this to the parent"));
}

#[test]
fn a_task_self_message_uses_the_task_lane() {
    let mut run = offering(GIT.name());
    run.event.event_type = TurnKind::SubagentMsg;
    let task = crate::engine::recovery_tests::task();
    run.event.actor = format!("subagent:{}", task.durable_task_id).into();
    let label = format!("{} (task)", task.durable_task_id);
    run.durable_task = Some(task);
    let received = prompt(&run);
    assert!(received.instructions.contains(&label));
    assert!(received.instructions.contains("came from your own lane"));
}

#[test]
fn only_a_typed_answer_has_question_context() {
    let mut run = offering(GIT.name());
    run.event.event_type = TurnKind::Continuation;
    let marker = "an answer to a prior question";
    assert!(!prompt(&run).instructions.contains(marker));
    run.event.request_json =
        r#"{"message":"Continue","asked_turn_id":"019f0000-0000-7000-8000-000000000002"}"#.into();
    assert!(prompt(&run).instructions.contains(marker));
}
