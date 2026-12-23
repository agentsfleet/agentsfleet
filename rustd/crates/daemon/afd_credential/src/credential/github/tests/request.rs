//! What a mint asks GitHub for under `Full` vs `ReadOnly` run modes.

use serde_json::json;

use super::{GithubAccess, TokenRequest, full_installation, installed};

fn body(request: &TokenRequest) -> serde_json::Value {
    serde_json::to_value(request).expect("request serialises")
}

#[test]
fn full_access_sends_empty_body_for_full_installation_scope() {
    let request = TokenRequest::for_access(GithubAccess::Full, &full_installation());
    assert_eq!(body(&request), json!({}));
    assert!(request.permissions().is_none());
}

#[test]
fn read_only_downgrades_every_readable_permission_and_skips_write_only_workflows() {
    let request = TokenRequest::for_access(GithubAccess::ReadOnly, &full_installation());
    assert_eq!(
        body(&request),
        json!({
            "permissions": {
                "actions": "read",
                "checks": "read",
                "contents": "read",
                "issues": "read",
                "metadata": "read",
                "pull_requests": "read",
            }
        })
    );
}

#[test]
fn read_only_omits_unknown_permission_levels() {
    let inst = installed(json!({
        "contents": "write",
        "actions": "read",
        "packages": "maintain",
        "workflows": "write",
    }));
    let request = TokenRequest::for_access(GithubAccess::ReadOnly, &inst);
    assert_eq!(
        body(&request),
        json!({
            "permissions": {
                "actions": "read",
                "contents": "read",
            }
        })
    );
}
