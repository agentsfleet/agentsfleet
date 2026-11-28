//! Complete public requests reject ambiguous identities and unsafe recovery paths.
use af_wire::{
    activity::DurableTaskActivity,
    decision::{DecisionProfile, DecisionRequest, GoalDecisionPolicy},
    durable_task::{CheckpointPageInput, CheckpointPlaintext, DurableTaskEffectInput},
};
use garde::Validate;
use serde_json::{Value, json};

const ID: &str = "01900000-0000-7000-8000-000000000001";

fn errors(result: Result<(), garde::Report>) -> Vec<(String, String)> {
    result
        .err()
        .into_iter()
        .flat_map(|report| {
            report
                .iter()
                .map(|(path, error)| (path.to_string(), error.to_string()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn required<T>(value: Option<T>) -> serde_json::Result<T> {
    value.ok_or_else(|| {
        <serde_json::Error as serde::de::Error>::custom("complete request fixture field")
    })
}

#[test]
fn duplicate_question_and_choice_identities_are_rejected_at_their_fields() -> serde_json::Result<()>
{
    let question = json!({"name":"route","question":{"type":"choice","instructions":"Choose route",
        "options":[{"value":"WAIT","description":"Wait"},{"value":"DONE","description":"Finish"}]}});
    let mut request: DecisionRequest = serde_json::from_value(json!({"call_id":ID,
        "purpose":"goal","state":{},"questions":[question]}))?;
    assert_eq!(errors(request.validate()), vec![]);
    request
        .questions
        .push(required(request.questions.first())?.clone());
    assert_eq!(
        errors(request.validate()),
        vec![(
            "questions".into(),
            "decision question names must be unique".into()
        )]
    );
    request.questions.pop();
    let question = &mut required(request.questions.first_mut())?.question;
    assert!(matches!(
        question,
        af_wire::decision::DecisionQuestion::Choice { .. }
    ));
    if let af_wire::decision::DecisionQuestion::Choice { options, .. } = question {
        required(options.get_mut(1))?.value = "WAIT".into();
    }
    assert_eq!(
        errors(request.validate()),
        vec![(
            "questions[0].question.options".into(),
            "decision choices must have unique identities".into()
        )]
    );
    Ok(())
}

fn page(entries: &[Value]) -> serde_json::Result<CheckpointPageInput> {
    serde_json::from_value(
        json!({"fencing_token":7,"durable_task":{"durable_task_id":ID,"generation":2},
        "pin_id":ID,"digest":"a".repeat(64),"contents":{"page_number":0,"entries":entries,"history_objects":[]}}),
    )
}

#[test]
fn checkpoint_validation_rejects_unsafe_paths_links_and_noncanonical_digests()
-> serde_json::Result<()> {
    let valid = page(&[json!({"kind":"symlink","path":"src/link","target":"../data"})])?;
    assert_eq!(errors(valid.validate()), vec![]);
    for (entry, field, message) in [
        (
            json!({"kind":"directory","path":"../outside"}),
            "contents.entries[0].path",
            "expected a safe relative path",
        ),
        (
            json!({"kind":"symlink","path":"src/link","target":"/outside"}),
            "contents.entries[0].target",
            "expected a relative symlink",
        ),
    ] {
        assert_eq!(
            errors(page(&[entry])?.validate()),
            vec![(field.into(), message.into())]
        );
    }
    let mut invalid = valid;
    invalid.digest = "A".repeat(64);
    assert_eq!(
        errors(invalid.validate()),
        vec![("digest".into(), "expected lowercase SHA-256".into())]
    );
    Ok(())
}

#[test]
fn manifest_byte_bound_applies_even_when_individual_entries_are_valid() -> serde_json::Result<()> {
    let entry = json!({"kind":"directory","path":"a".repeat(4096)});
    assert_eq!(errors(page(&vec![entry.clone(); 250])?.validate()), vec![]);
    assert_eq!(
        errors(page(&vec![entry; 256])?.validate()),
        vec![(
            "contents".into(),
            "manifest page exceeds one mebibyte".into()
        )]
    );
    Ok(())
}

#[test]
fn publication_rejects_case_variant_workflow_paths_without_rejecting_adjacent_files()
-> serde_json::Result<()> {
    let mut input: DurableTaskEffectInput = serde_json::from_value(
        json!({"operation_id":ID,"fencing_token":7,
        "durable_task":{"durable_task_id":ID,"generation":2},"source_item_id":ID,"covered_input_sequence":3,
        "expected_head":"a".repeat(40),"tested_tree":"b".repeat(40),
        "changes":[{"path":".github/README.md","contents":"eA=="}]}),
    )?;
    assert_eq!(errors(input.validate()), vec![]);
    for path in [".GiThUb/WORKFLOWS/check.yml", ".github/workflows/check.yml"] {
        path.clone_into(&mut required(input.changes.first_mut())?.path);
        assert_eq!(
            errors(input.validate()),
            vec![(
                "changes[0].path".into(),
                "unsupported publication path".into()
            )]
        );
    }
    Ok(())
}

/// Numbers nothing forced are gone: a value past each retired cap proves,
/// and a size past its Postgres `BIGINT` column still does not.
#[test]
fn values_past_the_retired_caps_are_accepted() -> serde_json::Result<()> {
    let past = "m".repeat(2049);
    let profile: DecisionProfile = serde_json::from_value(json!({"model_id":ID,
        "revision":"r".repeat(129),"api":"typesafe","endpoint":past,"model":"decision-model",
        "accepted_models":vec![past.clone(); 9],
        "capabilities":{"noul":true,"choice":true,"score":true},"input_max_bytes":24_577}))?;
    assert_eq!(errors(profile.validate()), vec![]);
    let activity: DurableTaskActivity = serde_json::from_value(json!({"activity_id":ID,
        "durable_task_id":null,"source_turn_id":null,"operation":"capture","phase":"uploading",
        "provider":past,"model":past,"completed":200_001,"total":200_001,
        "bytes":{"acknowledged":68_719_476_737_u64,"missing":0,"reused":0}}))?;
    assert_eq!(errors(activity.validate()), vec![]);
    let mut plaintext: CheckpointPlaintext =
        serde_json::from_value(json!({"sha256":"a".repeat(64),"size":8_388_609,"kind":"file"}))?;
    assert_eq!(errors(plaintext.validate()), vec![]);
    plaintext.size = i64::MAX.unsigned_abs() + 1;
    assert_eq!(
        errors(plaintext.validate())
            .into_iter()
            .map(|(path, _message)| path)
            .collect::<Vec<_>>(),
        vec!["size".to_owned()]
    );
    Ok(())
}

/// utoipa takes only a literal, so the published bound is held to the ceiling.
#[cfg(feature = "openapi")]
#[test]
fn the_published_text_bounds_are_the_ceiling() -> serde_json::Result<()> {
    let schema = serde_json::to_value(
        <af_wire::decision::DecisionModelSettings as utoipa::PartialSchema>::schema(),
    )?;
    for field in ["endpoint", "evaluation_source_url"] {
        assert_eq!(
            schema.pointer(&format!("/properties/{field}/maxLength")),
            Some(&json!(af_validate::TEXT_MAX_CHARS)),
            "{field}"
        );
    }
    assert_eq!(
        schema.pointer("/properties/revision/maxLength"),
        Some(&json!(af_wire::decision::REVISION_MAX_BYTES))
    );
    Ok(())
}

/// A revision fills its btree index row and no more: 2,704 bytes less the
/// tuple header, the `uuid` key and the varlena header.
#[test]
fn a_revision_past_its_index_row_is_refused() -> serde_json::Result<()> {
    use af_wire::decision::REVISION_MAX_BYTES;
    assert_eq!(REVISION_MAX_BYTES, 2676);
    let profile = |revision: String| {
        serde_json::from_value::<DecisionProfile>(json!({"model_id":ID,"revision":revision,
            "api":"typesafe","endpoint":"https://example.test/decide","model":"decision-model",
            "accepted_models":["decision-model"],
            "capabilities":{"noul":true,"choice":true,"score":true},"input_max_bytes":1}))
    };
    assert_eq!(
        errors(profile("r".repeat(REVISION_MAX_BYTES))?.validate()),
        vec![]
    );
    assert_eq!(
        errors(profile("r".repeat(REVISION_MAX_BYTES + 1))?.validate())
            .into_iter()
            .map(|(path, _message)| path)
            .collect::<Vec<_>>(),
        vec!["revision".to_owned()]
    );
    Ok(())
}

// A stored profile that names `done` fails the read by naming the field, so
// the playbook replaces it rather than a run guessing at a threshold.
#[test]
fn a_goal_policy_that_still_names_done_is_refused_by_name() {
    let stored = json!({
        "questions_revision": "dt-goal-v1",
        "statement_min_bps": 9500,
        "continue_action": {"probability_bps": 8000, "confidence_bps": 7000},
        "wait": {"probability_bps": 8500, "confidence_bps": 7500},
        "done": {"probability_bps": 9500, "confidence_bps": 8500},
    });

    let refused = serde_json::from_value::<GoalDecisionPolicy>(stored)
        .err()
        .map(|error| error.to_string());

    assert!(
        refused
            .as_deref()
            .is_some_and(|error| error.contains("unknown field `done`")),
        "{refused:?}"
    );
}

/// A manifest page lists a workspace's files or the chunks of its volume: a
/// chunk is at most the size its page names, which is a power of two from
/// one sector to one object; a page of both is refused, and a page of files
/// writes no block list and no size, so it reads as it always has.
#[test]
fn a_manifest_page_lists_files_or_a_volumes_chunks() -> serde_json::Result<()> {
    use af_wire::durable_task::{
        CHECKPOINT_BLOCK_BYTES, CHECKPOINT_BLOCK_BYTES_MIN, CheckpointBlock, CheckpointEntry,
        CheckpointPage, block_bytes_allowed, one_layout,
    };
    use garde::Validate as _;

    let block = |size| CheckpointBlock {
        index: 3,
        size,
        sha256: "a".repeat(64),
        object: "0198f0c2-7a3e-7c1d-9b2e-000000000071".to_owned(),
    };
    let cut = |entries, blocks: Vec<CheckpointBlock>, block_bytes| CheckpointPage {
        page_number: 0,
        entries,
        history_objects: Vec::new(),
        blocks,
        block_bytes,
    };
    let page = |entries, blocks: Vec<CheckpointBlock>| {
        let block_bytes = (!blocks.is_empty()).then_some(CHECKPOINT_BLOCK_BYTES);
        cut(entries, blocks, block_bytes)
    };
    let directory = || CheckpointEntry::Directory {
        path: "src".to_owned(),
    };

    let volume = page(Vec::new(), vec![block(CHECKPOINT_BLOCK_BYTES)]);
    assert!(volume.validate().is_ok() && one_layout(&volume, &()).is_ok());
    assert!(block(CHECKPOINT_BLOCK_BYTES + 1).validate().is_err());
    assert!(
        block(0).validate().is_err(),
        "a chunk holds at least a byte"
    );
    assert!(one_layout(&page(vec![directory()], vec![block(1)]), &()).is_err());

    let files = serde_json::to_value(page(vec![directory()], Vec::new()))?;
    assert!(files.get("blocks").is_none(), "{files}");
    assert!(files.get("block_bytes").is_none(), "{files}");
    let read: CheckpointPage = serde_json::from_value(files)?;
    assert_eq!(read.blocks, Vec::new());
    let kept: CheckpointPage = serde_json::from_value(serde_json::to_value(&volume)?)?;
    assert_eq!(kept.blocks, volume.blocks);
    assert_eq!(kept.block_bytes, Some(CHECKPOINT_BLOCK_BYTES));

    let mebibyte = 1024 * 1024;
    let valid = |page: CheckpointPage| page.validate().is_ok();
    assert!(valid(cut(
        Vec::new(),
        vec![block(mebibyte)],
        Some(mebibyte)
    )));
    for (blocks, block_bytes, why) in [
        (
            vec![block(mebibyte + 1)],
            Some(mebibyte),
            "a block longer than its chunk",
        ),
        (vec![block(1)], None, "blocks with no size"),
        (Vec::new(), Some(mebibyte), "a size with no block"),
        (
            vec![block(1)],
            Some(3 * mebibyte),
            "a size that is no power of two",
        ),
        (vec![block(1)], Some(256), "a size under one sector"),
        (
            vec![block(1)],
            Some(2 * CHECKPOINT_BLOCK_BYTES),
            "a size over one object",
        ),
    ] {
        assert!(!valid(cut(Vec::new(), blocks, block_bytes)), "{why}");
    }
    let far = CheckpointBlock {
        index: u64::MAX / CHECKPOINT_BLOCK_BYTES,
        ..block(1)
    };
    assert!(
        valid(cut(Vec::new(), vec![far], Some(CHECKPOINT_BLOCK_BYTES))),
        "a chunk placed at the end of a 64-bit volume"
    );
    assert!(block_bytes_allowed(CHECKPOINT_BLOCK_BYTES_MIN) && !block_bytes_allowed(0));
    Ok(())
}
