//! The native publication page is walked in ordinal order, and the task's
//! cursors must agree with what the walk reconciled before the root acts.

use super::recovery_fixture::*;
use super::*;

fn refused_effect(ordinal: u64) -> DurableTaskEffect {
    let mut effect = publication_fixture::Publisher::receipt();
    effect.ordinal = ordinal;
    effect.state = DurableTaskEffectState::Refused;
    effect.commit = None;
    effect
}

#[tokio::test]
async fn a_refused_publication_is_reconciled_without_raising_the_confirmed_watermark()
-> crate::Result<()> {
    let mut native = receipts();
    native.effects = vec![refused_effect(1)];
    let script = Script::new([vec![say("Awaiting checks."), ended(false)]]);

    let output = execute(&script, &native, None).await?;

    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.effect_watermark, 0);
    assert!(
        native.reads.lock().is_ok_and(|reads| reads.is_empty()),
        "a settled refusal is not read back"
    );
    assert!(script.sent().first().is_some_and(|sent| sent.messages.iter().any(
        |message| matches!(
            message,
            guffbolt::Message::User { parts }
                if parts.iter().any(|part| part.as_text().is_some_and(|text| text.contains("native_publication_receipt")))
        )
    )));
    Ok(())
}

#[tokio::test]
async fn a_gap_in_publication_ordinals_or_a_disagreeing_task_cursor_blocks_every_action()
-> crate::Result<()> {
    for case in ["gap", "watermark", "endless"] {
        let mut native = receipts();
        match case {
            "gap" => native.effects = vec![refused_effect(2)],
            "watermark" => {
                // The native task claims a confirmation the page never showed.
                native.effects = vec![refused_effect(1)];
                let mut confirmed = publication_fixture::Publisher::receipt();
                confirmed.ordinal = 7;
                native.resolved = Some(confirmed);
            }
            _ => native.endless = true,
        }
        let script = Script::new([]);

        let output = execute(&script, &native, None).await?;

        assert!(script.sent().is_empty(), "{case}: the model was called");
        assert!(output.task.is_none(), "{case}");
        assert!(
            native
                .goals
                .requests
                .lock()
                .is_ok_and(|requests| requests.is_empty()),
            "{case}: a goal was assessed"
        );
    }
    Ok(())
}

// Value: protects=a refusal that moved the head between a run's two reads
// stops the run with nothing to save, and the run's own confirmed commit does
// not; fails_when=the record read after the page is saved over files on the
// old head, or a run stops for its own publication; seam=the read after the
// publication page.
#[tokio::test]
async fn a_head_the_page_did_not_confirm_stops_the_run_and_saves_nothing() -> crate::Result<()> {
    for (effect, another_writer) in [
        (refused_effect(1), true),
        // Its commit is the head the task moves to.
        (publication_fixture::Publisher::receipt(), false),
    ] {
        let mut native = receipts();
        if let Some(task) = native.goals.inputs.current_durable_task.as_mut() {
            task.target = pull_request("a", "b");
        }
        native.effects = vec![effect];
        native.moved_after_first_read = Some(pull_request("c", "d"));
        let script = Script::new([vec![say("Awaiting checks."), ended(false)]]);

        let output = execute(&script, &native, None).await?;

        assert_eq!(
            output.recovery.is_none(),
            another_writer,
            "{another_writer}"
        );
        assert_eq!(output.task.is_none(), another_writer, "{another_writer}");
        assert_eq!(
            script.sent().len(),
            usize::from(!another_writer),
            "{another_writer}"
        );
    }
    Ok(())
}

// Value: protects=a message a person sends while the run reads its task reaches
// the model instead of blocking the task; fails_when=a newer input between the
// two reads counts as a disagreement, or the second walk takes the run's own
// commit for another writer's; seam=the read after the publication page, with
// and without a publication it confirms.
#[tokio::test]
async fn an_input_sent_between_two_reads_is_taken_before_the_next_action() -> crate::Result<()> {
    for effects in [vec![], vec![publication_fixture::Publisher::receipt()]] {
        let mut native = receipts();
        if let Some(task) = native.goals.inputs.current_durable_task.as_mut() {
            task.target = pull_request("a", "b");
        }
        native.moved_after_first_read = (!effects.is_empty()).then(|| pull_request("c", "d"));
        native.effects = effects;
        native.inputs = vec![accepted(ITEM, 1)];
        native.inputs_from = 1;
        let script = Script::new([vec![say("Awaiting checks."), ended(false)]]);

        let output = execute(&script, &native, None).await?;

        let sent = recovery::first_messages(&script)?;
        assert_eq!(
            recovery::user_text_count(&sent, "Preserve the existing tests"),
            1
        );
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.covered_input_sequence, 1);
    }
    Ok(())
}

// Value: protects=a person reads that GitHub has not confirmed the last change;
// fails_when=the pending change reads as input that could not be read;
// seam=a publication still unknown when it is read back before the next action.
#[tokio::test]
async fn a_change_github_has_not_confirmed_is_the_reason_the_run_gives() -> crate::Result<()> {
    let mut native = receipts();
    let mut unknown = publication_fixture::Publisher::receipt();
    unknown.state = DurableTaskEffectState::Unknown;
    unknown.commit = None;
    native.effects = vec![unknown.clone()];
    native.resolved = Some(unknown);
    let script = Script::new([]);

    let output = execute(&script, &native, None).await?;

    assert!(
        script.sent().is_empty(),
        "nothing is done before it settles"
    );
    assert_eq!(
        output.result.outcome,
        stop_causes::failed(
            "GitHub has not confirmed the task's last change to its pull request yet"
        )
    );
    Ok(())
}
