//! Only GitHub's definite expected-head refusal reads as a moved head.

use super::head_moved;
use serde_json::json;

#[test]
fn only_the_expected_head_refusal_reads_as_a_moved_head() {
    let message = "Expected branch to point to \"0000\" but it did not. Pull and try again.";
    let refusal = json!({"path":["createCommitOnBranch"],"message":message});
    assert!(head_moved(
        &json!({"data":{"createCommitOnBranch":null},"errors":[&refusal]})
    ));
    assert!(head_moved(&json!({"data":null,"errors":[&refusal]})));
    for (answer, why) in [
        (json!({"errors":[]}), "no error names the head"),
        (
            json!({"errors":[{"path":["createCommitOnBranch"],"message":"Something went wrong"}]}),
            "another error",
        ),
        (
            json!({"errors":[{"path":["repository"],"message":message}]}),
            "another field",
        ),
        (
            json!({"errors":[&refusal,{"path":["createCommitOnBranch"],"message":"timeout"}]}),
            "a second error leaves the outcome open",
        ),
        (
            json!({"data":{"createCommitOnBranch":{"commit":{"oid":"1"}}},"errors":[&refusal]}),
            "a commit was answered",
        ),
        (json!({"message":"Bad Gateway"}), "a gateway body"),
    ] {
        assert!(!head_moved(&answer), "{why}");
    }
}

fn make_effect_input(
    expected_head: &str,
    tree: &str,
) -> Result<garde::Valid<af_wire::durable_task::DurableTaskEffectInput>, garde::Report> {
    use af_wire::durable_task::{
        DecisionDurableTaskVersion, DurableTaskEffectInput, DurableTaskFileChange,
    };
    garde::Unvalidated::new(DurableTaskEffectInput {
        operation_id: "01924f4e-0000-7000-8000-0000000000c3".to_owned(),
        fencing_token: 1,
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: "01924f4e-0000-7000-8000-0000000000a1".to_owned(),
            generation: 1,
        },
        source_item_id: "01924f4e-0000-7000-8000-0000000000d4".to_owned(),
        covered_input_sequence: 1,
        expected_head: expected_head.to_owned(),
        tested_tree: tree.to_owned(),
        changes: vec![DurableTaskFileChange {
            path: "obsolete.txt".to_owned(),
            contents: None,
        }],
    })
    .validate()
}

fn sample_target(head: &str, tree: &str) -> crate::durable_task::github::BoundPr {
    crate::durable_task::github::BoundPr {
        repository: "example/repo".to_owned(),
        repository_id: 42,
        installation_id: crate::durable_task::github::double::INSTALLATION,
        number: 9,
        branch: "repair".to_owned(),
        base: "main".to_owned(),
        head: head.to_owned(),
        tree: tree.to_owned(),
        url: "https://github.com/example/repo/pull/9".to_owned(),
    }
}

#[tokio::test]
async fn prepare_publish_and_reconcile_refuse_mismatched_heads_and_wrong_install()
-> Result<(), garde::Report> {
    use super::ReceiptIdentity;
    use crate::durable_task::effects::PublicationPermit;
    use crate::durable_task::github::double::{INSTALLATION, Origin};

    let head = "1111111111111111111111111111111111111111";
    let other = "2222222222222222222222222222222222222222";
    let tree = "3333333333333333333333333333333333333333";
    let target = sample_target(head, tree);
    let origin = Origin::start(Vec::new()).await;

    let wrong_head_input = make_effect_input(other, tree)?;
    assert!(
        origin
            .session(false)
            .prepare_tree(&target, &wrong_head_input)
            .await
            .err()
            .is_some()
    );
    let wrong_permit = PublicationPermit::for_test(
        jiff::Timestamp::UNIX_EPOCH,
        "eff-1".to_owned(),
        target,
        &wrong_head_input,
    );
    assert!(
        origin
            .session(false)
            .publish(wrong_permit)
            .await
            .err()
            .is_some()
    );
    assert!(
        origin
            .session(true)
            .reconcile_locator(
                "example/repo",
                "repair",
                42,
                INSTALLATION + 1,
                ReceiptIdentity {
                    effect: "eff-5",
                    head,
                    tree,
                },
            )
            .await
            .err()
            .is_some()
    );
    Ok(())
}

#[tokio::test]
async fn publish_handles_moved_head_mismatched_tree_and_missing_oid() -> Result<(), garde::Report> {
    use super::Published;
    use crate::durable_task::effects::PublicationPermit;
    use crate::durable_task::github::double::{Origin, Reply};

    let head = "1111111111111111111111111111111111111111";
    let other = "2222222222222222222222222222222222222222";
    let tree = "3333333333333333333333333333333333333333";
    let target = sample_target(head, tree);
    let moved_err = json!({
        "data": {"createCommitOnBranch": null},
        "errors": [{"path": ["createCommitOnBranch"], "message": "Expected branch to point to \"1111\" but it did not."}]
    });
    let wrong_tree = json!({
        "data": {"createCommitOnBranch": {"commit": {
            "oid": "4444444444444444444444444444444444444444",
            "tree": {"oid": other},
            "parents": {"nodes": [{"oid": head}]}
        }}}
    });
    let no_oid = json!({
        "data": {"createCommitOnBranch": {"commit": {
            "tree": {"oid": tree},
            "parents": {"nodes": [{"oid": head}]}
        }}}
    });
    let origin = Origin::start(vec![
        Reply::json(&moved_err),
        Reply::status(500),
        Reply::json(&wrong_tree),
        Reply::json(&no_oid),
    ])
    .await;
    let valid_input = make_effect_input(head, tree)?;
    let permit = |id: &str| {
        PublicationPermit::for_test(
            jiff::Timestamp::UNIX_EPOCH,
            id.to_owned(),
            target.clone(),
            &valid_input,
        )
    };
    assert!(matches!(
        origin.session(false).publish(permit("eff-2")).await,
        Ok(Published::Stale)
    ));
    assert!(
        origin
            .session(false)
            .publish(permit("eff-3"))
            .await
            .err()
            .is_some()
    );
    assert!(
        origin
            .session(false)
            .publish(permit("eff-4"))
            .await
            .err()
            .is_some()
    );
    Ok(())
}
