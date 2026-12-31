//! Delivery context follows the event and its source on the current turn.
use super::{offering, prompt};
use af_wire::turn::TurnKind;
use afr_tools::catalog::{GIT, TASK_START};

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
    assert!(receipt.instructions.contains("distinct child lanes"));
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

#[test]
fn typed_answers_and_machine_steers_receive_different_context() {
    let mut run = offering(TASK_START.name());
    run.event.actor = "steer:api".into();
    run.task_source = None;
    assert!(prompt(&run).instructions.contains("signed-in user message"));
    run.event.event_type = TurnKind::Continuation;
    assert!(
        !prompt(&run)
            .instructions
            .contains("resume the original work")
    );
    run.event.request_json =
        r#"{"message":"Continue","asked_turn_id":"019f0000-0000-7000-8000-000000000002"}"#.into();
    let result = prompt(&run);
    assert!(result.instructions.contains("resume the original work"));
    assert!(!result.instructions.contains("signed-in user message"));
}
