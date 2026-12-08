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
