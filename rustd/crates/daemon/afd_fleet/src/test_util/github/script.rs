//! The replies a suite scripts for the pull request `example/linkwarden` 101:
//! its head check, a moved head, and a publication.

use serde_json::{Value, json};

use super::Server;

/// The commit `main`, the scripted pull request's base, points at: no read
/// follows it.
const BASE: &str = "0000000000000000000000000000000000000000";

fn endpoint_at(branch: &str, sha: &str) -> Value {
    json!({"ref": branch, "sha": sha, "repo": {"id": 101, "full_name": "example/linkwarden", "default_branch": "main"}})
}

fn push_gh(server: &Server, method: &str, path: &str, response: &Value) {
    server.push(json!({
        "fixture_request": {"method": method, "path": format!("/repos/example/linkwarden/{path}")},
        "response": response
    }));
}

/// The open pull request 101 of `example/linkwarden` and its unprotected
/// `repair` branch, both at `head`: the head check before a run or a publish.
pub fn script_head_check(server: &Server, head: &str) {
    push_gh(
        server,
        "GET",
        "pulls/101",
        &json!({
            "number": 101, "state": "open", "merged": false,
            "head": endpoint_at("repair", head), "base": endpoint_at("main", BASE)
        }),
    );
    push_gh(
        server,
        "GET",
        "branches/repair",
        &json!({"protected": false, "commit": {"sha": head}}),
    );
}

/// [`script_head_check`], then `head`'s commit read as holding `tree`.
pub fn script_head_moved(server: &Server, head: &str, tree: &str) {
    script_head_check(server, head);
    push_gh(
        server,
        "GET",
        &format!("git/commits/{head}"),
        &json!({"sha": head, "tree": {"sha": tree}}),
    );
}

/// One publication of `file_path` on top of `parent_head`: the head check,
/// the parent's tree, the blob, the new tree and the commit `new_commit`.
#[expect(
    clippy::too_many_arguments,
    reason = "scripted GitHub publication fixture"
)]
pub fn script_publish(
    server: &Server,
    parent_head: &str,
    parent_tree: &str,
    blob_b64: &str,
    blob_sha: &str,
    file_path: &str,
    new_tree: &str,
    new_commit: &str,
) {
    script_head_moved(server, parent_head, parent_tree);
    push_gh(
        server,
        "GET",
        &format!("git/trees/{parent_tree}"),
        &json!({"tree": [], "truncated": false}),
    );
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/blobs",
            "body": {"encoding": "base64", "content": blob_b64}},
        "response": {"sha": blob_sha}
    }));
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/trees",
            "body": {"base_tree": parent_tree, "tree": [{"path": file_path, "mode": "100644", "type": "blob", "sha": blob_sha}]}},
        "response": {"sha": new_tree}
    }));
    server.push(json!({
        "fixture_request": {
            "method": "POST", "path": "/graphql", "publication": true,
            "expected_head": parent_head,
            "file_changes": {"additions": [{"path": file_path, "contents": blob_b64}], "deletions": []}
        },
        "response": {"data": {"createCommitOnBranch": {"commit": {
            "oid": new_commit, "tree": {"oid": new_tree},
            "parents": {"nodes": [{"oid": parent_head}]}
        }}}}
    }));
}
