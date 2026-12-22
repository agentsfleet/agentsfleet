//! A continuation keeps the daemon's task source through a capture and a
//! restore, and a saved source of another length refuses the capture.

use super::turn_recovery_tests::{id, payload, root};
use super::{TurnRecovery, TurnSnapshot};
use af_wire::run::{TaskSource, TurnResume, TurnWorkspace};

#[test]
fn chained_continuation_trusted_task_source_captures_and_restores() -> crate::Result<()> {
    let mut run = payload();
    run.event.event_type = af_wire::turn::TurnKind::Continuation;
    run.event.turn_id = id(13).0.into();
    run.event.request_json = serde_json::json!({"message": "approved", "asked_turn_id": id(12).0})
        .to_string()
        .into();
    let origin = TaskSource {
        turn_id: id(11).0,
        bytes: 24,
    };
    run.task_source = Some(origin.clone());
    let mut state = root()?;
    state.folds.clear();
    state.task_source = Some(origin.clone());
    let snapshot = TurnSnapshot::capture(&run, TurnWorkspace::ApiOnly, None, state)?;
    assert_eq!(snapshot.scope.turn_id, id(12));
    let descriptor = TurnResume {
        checkpoint_id: id(16),
        generation: 1,
        format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
        scope: snapshot.scope,
        manifest_root: af_core::etag::sha256_hex(b"manifest"),
        history_digest: af_core::etag::sha256_hex(&snapshot.history),
    };
    run.turn_resume = Some(descriptor.clone());
    let recovered = TurnRecovery {
        descriptor,
        history: snapshot.history,
        adopted: vec![],
        workspace: TurnWorkspace::ApiOnly,
    };
    let restored = recovered.restore(&run, TurnWorkspace::ApiOnly, &crate::fixture::scrub())?;
    assert_eq!(restored.task_source, Some(origin));
    let mut wrong = root()?;
    wrong.folds.clear();
    wrong.task_source = Some(TaskSource {
        turn_id: id(11).0,
        bytes: 99,
    });
    assert!(
        TurnSnapshot::capture(&run, TurnWorkspace::ApiOnly, None, wrong).is_err_and(|failure| {
            failure.code() == af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
        })
    );
    Ok(())
}

// Value: protects=chained multi-question continuations (T1 -> T2 -> T3) restore
// and re-save against the daemon-resolved root asking turn T1; fails_when=scope()
// derives turn_id from 1-hop asked_turn_id T2 instead of RunPayload.checkpoint_turn_id
// (O-06); why_new=prior test only checked 1-hop fallback; seam=TurnSnapshot::capture
// and TurnRecovery::restore on T3 resuming T2 resuming T1.
#[test]
fn chained_question_answer_binds_daemon_root_checkpoint_turn() -> crate::Result<()> {
    let mut run = payload();
    run.event.event_type = af_wire::turn::TurnKind::Continuation;
    run.event.turn_id = id(13).0.into();
    run.event.request_json = serde_json::json!({"message": "answer Q2", "asked_turn_id": id(12).0})
        .to_string()
        .into();
    // Daemon resolved `loops.root_asking_turn(T3) == T1 (id(11))`.
    run.checkpoint_turn_id = Some(id(11).0.into());
    let mut state = root()?;
    state.folds.clear();
    state.task_source = None;
    let snapshot = TurnSnapshot::capture(&run, TurnWorkspace::ApiOnly, None, state)?;
    assert_eq!(snapshot.scope.turn_id, id(11));

    let descriptor = TurnResume {
        checkpoint_id: id(16),
        generation: 2,
        format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
        scope: snapshot.scope.clone(),
        manifest_root: af_core::etag::sha256_hex(b"manifest"),
        history_digest: af_core::etag::sha256_hex(&snapshot.history),
    };
    run.turn_resume = Some(descriptor.clone());
    let recovered = TurnRecovery {
        descriptor: descriptor.clone(),
        history: snapshot.history.clone(),
        adopted: vec![],
        workspace: TurnWorkspace::ApiOnly,
    };
    recovered.restore(&run, TurnWorkspace::ApiOnly, &crate::fixture::scrub())?;

    // Scope verification remains independent: a mismatched 1-hop turn_resume is refused.
    let mut wrong_descriptor = descriptor;
    wrong_descriptor.scope.turn_id = id(12);
    run.turn_resume = Some(wrong_descriptor.clone());
    let mismatched = TurnRecovery {
        descriptor: wrong_descriptor,
        history: snapshot.history,
        adopted: vec![],
        workspace: TurnWorkspace::ApiOnly,
    };
    assert!(
        mismatched
            .restore(&run, TurnWorkspace::ApiOnly, &crate::fixture::scrub())
            .is_err_and(|failure| {
                failure.code() == af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
            })
    );
    Ok(())
}
