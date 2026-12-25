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
async fn prepare_and_publish_refuse_a_head_that_is_not_the_bound_one() -> Result<(), garde::Report>
{
    use crate::durable_task::effects::PublicationPermit;
    use crate::durable_task::github::double::Origin;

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

/// What looking for the publication `eff-1` answered.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Commit(String),
    Unknown,
    Refused(crate::durable_task::DurableTaskRefusal),
}

/// Looks for `eff-1`, written on `HEAD` as `TREE`, over the history `replies`
/// hold, and answers with every request it took.
async fn reconciled(
    replies: Vec<crate::durable_task::github::double::Reply>,
    installation_id: u64,
) -> (Found, Vec<String>) {
    use super::{ReceiptIdentity, Reconciled};
    use crate::durable_task::github::double::Origin;

    let origin = Origin::start(replies).await;
    let mut target = sample_target(HEAD, TREE);
    target.installation_id = installation_id;
    let receipt = ReceiptIdentity {
        effect: "eff-1",
        head: HEAD,
        tree: TREE,
        recorded_at: jiff::Timestamp::UNIX_EPOCH,
    };
    let found = match origin.session(true).reconcile(&target, receipt).await {
        Ok(Reconciled::Confirmed(commit)) => Found::Commit(commit),
        Ok(Reconciled::Unknown) => Found::Unknown,
        Err(error) => match error.kind() {
            crate::error::ErrorKind::DurableTaskRefused { reason } => Found::Refused(*reason),
            other => unreachable!("not a refusal: {other}"),
        },
    };
    (found, origin.requests())
}

const HEAD: &str = "1111111111111111111111111111111111111111";
const TREE: &str = "3333333333333333333333333333333333333333";

/// One page of history holding `nodes`, naming the `next` page when there is
/// one.
fn page(
    nodes: &[serde_json::Value],
    next: Option<&str>,
) -> crate::durable_task::github::double::Reply {
    crate::durable_task::github::double::Reply::json(&json!({"data": {"repository": {
        "databaseId": 42, "ref": {"target": {"history": {
            "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next.unwrap_or("last")},
            "nodes": nodes
        }}}
    }}}))
}

/// A person's commit.
fn commit(oid: &str) -> serde_json::Value {
    json!({"oid": oid, "message": "someone's work", "tree": {"oid": "t"},
        "parents": {"nodes": [{"oid": "p"}]}})
}

/// The publication's own commit, on `parent`.
fn publication(parent: &str) -> serde_json::Value {
    json!({"oid": "found", "message": "Continue\n\nagentsfleet-effect:eff-1",
        "tree": {"oid": TREE}, "parents": {"nodes": [{"oid": parent}]}})
}

// Value: protects=a publication whose answer was lost is found however many
// commits people pushed on top of it; fails_when=only the newest page is read;
// seam=the branch's history, two pages deep.
#[tokio::test]
async fn a_lost_publication_is_found_behind_a_page_of_later_commits() {
    let later: Vec<_> = (0..100).map(|number| commit(&number.to_string())).collect();

    let (found, requests) = reconciled(
        vec![
            page(&later, Some("cursor")),
            page(&[publication(HEAD), commit(HEAD)], Some("more")),
        ],
        7,
    )
    .await;

    assert_eq!(found, Found::Commit("found".to_owned()));
    assert_eq!(requests, ["POST /graphql", "POST /graphql"]);
}

// Value: protects=a branch without the publication never reads as published,
// and its whole past is never walked; seam=the head it was written on, the end
// of the history, and a commit that names it on another parent.
#[tokio::test]
async fn a_history_without_the_publication_stays_unknown() {
    for (pages, asked) in [
        (vec![page(&[commit("a"), commit(HEAD)], Some("older"))], 1),
        (vec![page(&[commit("a")], None)], 1),
        (vec![page(&[], Some("older")), page(&[], None)], 2),
        (vec![page(&[publication("elsewhere")], Some("older"))], 1),
    ] {
        let (found, requests) = reconciled(pages, 7).await;
        assert_eq!(found, Found::Unknown);
        assert_eq!(requests.len(), asked);
    }
}

#[tokio::test]
async fn a_history_that_cannot_be_read_leaves_the_outcome_open() {
    use crate::durable_task::DurableTaskRefusal::{EffectUncertain, InvalidTarget};
    use crate::durable_task::github::double::Reply;

    let unnamed = json!({"message": "agentsfleet-effect:eff-1", "tree": {"oid": TREE},
        "parents": {"nodes": [{"oid": HEAD}]}});
    for answer in [
        Reply::json(&json!({"errors": [{"message": "unavailable"}]})),
        Reply::json(&json!({"data": {"repository": {"databaseId": 43}}})),
        Reply::json(&json!({"data": {"repository": {"databaseId": 42, "ref": null}}})),
        Reply::json(&json!({"data": {"repository": {"databaseId": 42,
            "ref": {"target": {"history": {"nodes": null}}}}}})),
        page(&[unnamed], None),
    ] {
        let (found, _requests) = reconciled(vec![answer], 7).await;
        assert_eq!(found, Found::Refused(EffectUncertain));
    }
    let (found, requests) = reconciled(Vec::new(), 8).await;
    assert_eq!(found, Found::Refused(InvalidTarget));
    assert!(
        requests.is_empty(),
        "another installation's branch is not read"
    );
}
