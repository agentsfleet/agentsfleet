//! The daemon's header proof cannot substitute another scope or folded prefix.

use af_core::error_code;
use af_wire::run::{CheckpointOperationId, FoldRef, TurnPrivateRoot, TurnScope, TurnWorkspace};
use serde_json::json;
use std::error::Error as _;

use super::root;

const ID: &str = "01900000-0000-7000-8000-000000000001";
const OTHER: &str = "01900000-0000-7000-8000-000000000002";

fn scope() -> TurnScope {
    TurnScope {
        workspace_id: CheckpointOperationId(ID.into()),
        fleet_id: CheckpointOperationId(ID.into()),
        turn_id: CheckpointOperationId(ID.into()),
        workspace: TurnWorkspace::ApiOnly,
    }
}

fn saved(scope: &TurnScope, folds: &[FoldRef]) -> TurnPrivateRoot {
    TurnPrivateRoot {history: json!({"format":af_wire::run::TURN_CHECKPOINT_FORMAT,"scope":scope,"model":"accepted-model", "provider":"accepted-provider",
        "root":{"messages":[{"kind":"opaque engine message"}],"driver":{"answers":["accepted answer"],"completed_steps":1,
            "children":{"next":1,"started":1,"children":[]}},"memory":{},"pinned":0,"folds":folds}}).to_string()}
}

#[test]
fn saved_roots_bind_the_issued_model_and_each_scope_dimension() -> crate::Result<()> {
    let original = scope();
    let bytes = saved(&original, &[]);
    root::validate(
        &bytes,
        &original,
        &[],
        Some(("accepted-model", "accepted-provider")),
    )?;
    for field in 0..3 {
        let mut changed = original.clone();
        match field {
            0 => changed.workspace_id = CheckpointOperationId(OTHER.into()),
            1 => changed.fleet_id = CheckpointOperationId(OTHER.into()),
            _ => changed.turn_id = CheckpointOperationId(OTHER.into()),
        }
        assert!(
            root::validate(&bytes, &changed, &[], None)
                .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
        );
    }
    assert!(
        root::validate(
            &bytes,
            &original,
            &[],
            Some(("different-model", "accepted-provider"))
        )
        .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    root::validate(&bytes, &original, &[], None)?;
    Ok(())
}

// Value: protects=a long turn, or one on a model with a long name, resumes;
// fails_when=the saved root is refused for how many messages it folded or how
// long its model's name is; seam=root::validate, on both save and restore.
#[test]
fn a_root_with_many_folds_and_a_long_model_name_is_accepted()
-> Result<(), Box<dyn std::error::Error>> {
    let scope = scope();
    let folds: Vec<_> = (1..=16_385_u32)
        .map(|fold| FoldRef {
            turn_id: CheckpointOperationId(format!("01900000-0000-7000-8000-{:012x}", fold + 1)),
            sequence: fold.into(),
        })
        .collect();
    let mut history: serde_json::Value = serde_json::from_str(&saved(&scope, &folds).history)?;
    let (model, provider) = ("m".repeat(1_025), "p".repeat(129));
    for (field, name) in [("model", &model), ("provider", &provider)] {
        *history.get_mut(field).ok_or("fixture names both")? = json!(name);
    }
    let bytes = TurnPrivateRoot {
        history: history.to_string(),
    };

    root::validate(&bytes, &scope, &folds, Some((&model, &provider)))?;
    Ok(())
}

#[test]
fn a_root_cannot_silently_advance_only_its_fold_cursor() -> crate::Result<()> {
    let scope = scope();
    let fold = FoldRef {
        turn_id: CheckpointOperationId(OTHER.into()),
        sequence: 3,
    };
    let bytes = saved(&scope, std::slice::from_ref(&fold));
    root::validate(&bytes, &scope, std::slice::from_ref(&fold), None)?;
    assert!(
        root::validate(&bytes, &scope, &[], None)
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    let duplicate = [
        fold.clone(),
        FoldRef {
            sequence: 4,
            ..fold
        },
    ];
    assert!(
        root::validate(&saved(&scope, &duplicate), &scope, &duplicate, None)
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    Ok(())
}

#[test]
fn a_folded_task_source_is_accepted_with_its_exact_fold_proof()
-> Result<(), Box<dyn std::error::Error>> {
    let scope = scope();
    let folds = [FoldRef {
        turn_id: CheckpointOperationId(OTHER.into()),
        sequence: 3,
    }];
    let mut history: serde_json::Value = serde_json::from_str(&saved(&scope, &folds).history)?;
    history
        .get_mut("root")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("fixture missing its root object")?
        .insert("task_source".into(), json!({"turn_id": OTHER, "bytes": 27}));
    let bytes = TurnPrivateRoot {
        history: history.to_string(),
    };
    root::validate(&bytes, &scope, &folds, None)?;
    assert!(
        root::validate(&bytes, &scope, &[], None)
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    for invalid in [
        json!({"turn_id": ID, "bytes": 27}),
        json!({"turn_id": "01900000-0000-7000-8000-000000000003", "bytes": 27}),
        json!({"turn_id": "broken", "bytes": 27}),
        json!({"turn_id": OTHER, "bytes": af_wire::protocol::MESSAGE_BYTES_MAX + 1}),
        json!({"turn_id": OTHER, "bytes": 27, "extra": true}),
    ] {
        *history
            .pointer_mut("/root/task_source")
            .ok_or("fixture missing its task source")? = invalid;
        let bytes = TurnPrivateRoot {
            history: history.to_string(),
        };
        assert!(
            root::validate(&bytes, &scope, &folds, None)
                .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
        );
    }
    Ok(())
}

#[test]
fn a_corrupt_root_keeps_its_cause_and_hides_its_contents() {
    let bytes = TurnPrivateRoot {
        history: "private broken saved text".to_owned(),
    };
    let failure = root::validate(&bytes, &scope(), &[], None).err();
    assert!(failure.as_ref().is_some_and(|fault| fault.code()
        == error_code::RUN_CHECKPOINT_INCOMPATIBLE
        && fault.source().is_some()
        && !fault.to_string().contains(&bytes.history)));
}

// Value: protects=a saved prefix replays its folds in conversation order;
// fails_when=the sequence-order clause is dropped from the root proof;
// why_new=only duplicate fold turns had a case; seam=root::validate on a root
// whose two distinct folds run backwards or repeat a sequence.
#[test]
fn folds_out_of_sequence_order_are_incompatible() -> crate::Result<()> {
    const THIRD: &str = "01900000-0000-7000-8000-000000000003";
    let scope = scope();
    let fold = |turn: &str, sequence| FoldRef {
        turn_id: CheckpointOperationId(turn.into()),
        sequence,
    };
    let ordered = [fold(OTHER, 3), fold(THIRD, 4)];
    root::validate(&saved(&scope, &ordered), &scope, &ordered, None)?;
    for folds in [
        [fold(OTHER, 4), fold(THIRD, 3)],
        [fold(OTHER, 3), fold(THIRD, 3)],
    ] {
        assert!(
            root::validate(&saved(&scope, &folds), &scope, &folds, None)
                .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE),
            "{folds:?}"
        );
    }
    Ok(())
}

// Value: protects=runner-private root fields (including stopped_daemons and
// future engine state) remain opaque to daemon proof validation while top-level
// envelope fields stay strict; fails_when=Proof re-introduces deny_unknown_fields
// or shadow-parses runner-private fields; why_new=prior tests only passed a fixed
// root field set; seam=root::validate on TurnPrivateRoot with extra root keys and
// extra envelope keys.
#[test]
fn runner_private_root_fields_are_opaque_while_envelope_stays_strict()
-> Result<(), Box<dyn std::error::Error>> {
    let scope = scope();
    let mut history: serde_json::Value = serde_json::from_str(&saved(&scope, &[]).history)?;
    let long_cmd = "x".repeat(5000);
    let root_obj = history
        .get_mut("root")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("fixture missing its root object")?;
    root_obj.insert(
        "stopped_daemons".into(),
        json!([{"process_id": 0, "command_line": long_cmd}]),
    );
    root_obj.insert("future_runner_field".into(), json!({"nested": [1, 2, 3]}));
    let valid = TurnPrivateRoot {
        history: history.to_string(),
    };
    root::validate(&valid, &scope, &[], None)?;

    history
        .as_object_mut()
        .ok_or("fixture missing top-level object")?
        .insert("unexpected_envelope_field".into(), json!(true));
    let tampered = TurnPrivateRoot {
        history: history.to_string(),
    };
    assert!(
        root::validate(&tampered, &scope, &[], None)
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_INCOMPATIBLE)
    );
    Ok(())
}
