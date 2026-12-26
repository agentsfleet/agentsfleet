//! What GitHub refuses: an answer that wrote nothing, and a workflow file this
//! installation may not change.

use serde_json::json;

use super::super::refusal;
use super::{HEAD, TREE, make_effect_input, sample_target};

/// GitHub's words when an installation lacks the permission a change needs.
const NOT_ALLOWED: &str = "refusing to allow a GitHub App to create or update workflow `.github/workflows/check.yml` without `workflows` permission";

// Value: protects=a change GitHub refused leaves the task free to go on, and one
// that may have landed never reads as refused; fails_when=a refusal is held as
// unknown, or an answer that proves nothing is taken for a refusal;
// seam=GitHub's answer to one mutation.
#[test]
fn only_an_answer_that_wrote_nothing_reads_as_a_refusal() {
    let error = |message: &str| json!({"path":["createCommitOnBranch"],"message":message});
    let said = |errors: &serde_json::Value| {
        let answered = refusal(&json!({"data":{"createCommitOnBranch":null},"errors":errors}));
        assert_eq!(refusal(&json!({"data":null,"errors":errors})), answered);
        answered
    };
    assert_eq!(
        said(&json!([error(NOT_ALLOWED)])).as_deref(),
        Some(NOT_ALLOWED)
    );
    assert_eq!(
        said(&json!([error("one"), error("two")])).as_deref(),
        Some("one; two")
    );
    for (errors, why) in [
        (json!([]), "nothing was said"),
        (
            json!([{"path":["createCommitOnBranch"]}]),
            "no reason was given",
        ),
        (
            json!([error(
                "Something went wrong while executing your query. This may be the result of a timeout, or it could be a GitHub bug."
            )]),
            "GitHub does not know either",
        ),
    ] {
        assert_eq!(said(&errors), None, "{why}");
    }
    let written = json!({"data":{"createCommitOnBranch":{"commit":{"oid":"1"}}},
        "errors":[error(NOT_ALLOWED)]});
    assert_eq!(refusal(&written), None, "a commit was answered");
    assert_eq!(
        refusal(&json!({"message":"Bad Gateway"})),
        None,
        "a gateway"
    );
}

// Value: protects=a workflow file the installation may not change is refused
// before anything is sent, and every other change is not; seam=the changes
// against the permission the session's token holds.
#[tokio::test]
async fn a_workflow_file_needs_the_workflows_permission() -> Result<(), garde::Report> {
    use crate::durable_task::github::{double, http::Session};
    use af_wire::durable_task::DurableTaskFileChange;

    let origin = double::Origin::start(Vec::new()).await;
    let session = |edits_workflows| {
        let mut credential = double::credential();
        credential.edits_workflows = edits_workflows;
        Session::new(&origin.client, credential, double::INSTALLATION, false)
    };
    let changing = |path: &str, contents: Option<&str>| {
        make_effect_input(HEAD, TREE).map(|input| {
            let mut input = input.into_inner();
            input.changes.push(DurableTaskFileChange {
                path: path.to_owned(),
                contents: contents.map(str::to_owned),
            });
            input
        })
    };
    let edited = changing(".github/workflows/check.yml", Some("Zml4"))?;
    let refused = session(false).withheld(&edited);
    assert_eq!(
        refused,
        Some(
            "This change edits a workflow file, and the agentsfleet GitHub App does not have the Workflows permission for this account. An owner can allow it in GitHub: Settings, then GitHub Apps, then agentsfleet, then Configure. Nothing was published."
        )
    );
    assert_eq!(session(true).withheld(&edited), None);
    for (path, contents) in [
        (".github/workflows/check.yml", None),
        (".github/dependabot.yml", Some("Zml4")),
        ("docs/.github/workflows/check.yml", Some("Zml4")),
    ] {
        assert_eq!(session(false).withheld(&changing(path, contents)?), None);
    }
    assert!(origin.requests().is_empty(), "nothing was sent");
    Ok(())
}

#[tokio::test]
async fn a_refused_mutation_is_told_in_githubs_own_words() -> Result<(), garde::Report> {
    use super::super::Published;
    use crate::durable_task::effects::PublicationPermit;
    use crate::durable_task::github::double::{Origin, Reply};

    let answer = json!({"data": {"createCommitOnBranch": null}, "errors": [{"type": "FORBIDDEN",
        "path": ["createCommitOnBranch"], "message": format!("{NOT_ALLOWED}.")}]});
    let origin = Origin::start(vec![Reply::json(&answer)]).await;
    let (input, target) = (make_effect_input(HEAD, TREE)?, sample_target(HEAD, TREE));
    let at = jiff::Timestamp::UNIX_EPOCH;
    let permit = PublicationPermit::for_test(at, "eff-1".to_owned(), target, &input);

    let Ok(Published::Refused(said)) = origin.session(false).publish(permit).await else {
        unreachable!("GitHub refused the change");
    };

    assert_eq!(
        said,
        "GitHub refused this change: refusing to allow a GitHub App to create or update workflow `.github/workflows/check.yml` without `workflows` permission. Nothing was published."
    );
    Ok(())
}
