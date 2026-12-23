//! What a token may carry that was not explicitly listed on the installation:
//! GitHub's ambient `metadata: read`, and nothing else.

use serde_json::json;

use super::{GithubAccess, Overreach, granted, installed};

#[test]
fn verify_refuses_an_uninstalled_read_other_than_metadata() {
    let inst = installed(json!({"contents": "write"}));
    for access in [GithubAccess::ReadOnly, GithubAccess::Full] {
        for stranger in ["administration", "secrets"] {
            assert_eq!(
                granted(json!({"contents": "read", stranger: "read"})).verify(access, &inst),
                Err(Overreach::Permissions),
                "{access:?} granted uninstalled {stranger}: read"
            );
        }
    }
}

#[test]
fn verify_admits_ambient_metadata_read() {
    let inst = installed(json!({"contents": "write"}));
    for access in [GithubAccess::ReadOnly, GithubAccess::Full] {
        assert_eq!(
            granted(json!({"contents": "read", "metadata": "read"})).verify(access, &inst),
            Ok(()),
            "{access:?}"
        );
    }
}

#[test]
fn verify_refuses_metadata_above_read() {
    let inst = installed(json!({"contents": "write"}));
    assert_eq!(
        granted(json!({"contents": "read", "metadata": "write"})).verify(GithubAccess::Full, &inst),
        Err(Overreach::Permissions)
    );
}
