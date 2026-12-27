#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use garde::Validate as _;

use super::{
    AccessNamespace, CreateAccessRestrictionRequest, CreateFleetRepositoryRequest, GitProvider,
    namespace, provider,
};

#[test]
fn restriction_and_repository_requests_apply_defaults() {
    let restriction: CreateAccessRestrictionRequest<'_> =
        serde_json::from_str(r#"{"name":"sandbox-secret"}"#).expect("parses");
    assert_eq!(restriction.namespace, AccessNamespace::Vault);
    assert_eq!(restriction.namespace.as_str(), namespace::VAULT);
    assert_eq!(AccessNamespace::Mcp.as_str(), namespace::MCP);
    assert_eq!(restriction.name, "sandbox-secret");
    restriction.validate().expect("valid restriction");

    let repo: CreateFleetRepositoryRequest<'_> =
        serde_json::from_str(r#"{"repository":"agentsfleet/linkwarden"}"#).expect("parses");
    assert_eq!(repo.provider, GitProvider::Github);
    assert_eq!(repo.provider.as_str(), provider::GITHUB);
    assert_eq!(GitProvider::Gitlab.as_str(), provider::GITLAB);
    assert_eq!(repo.repository, "agentsfleet/linkwarden");
    assert!(repo.base_branch.is_none());
    repo.validate().expect("valid github repo");

    let blank_branch: CreateFleetRepositoryRequest<'_> =
        serde_json::from_str(r#"{"repository":"acme/app","base_branch":"   "}"#).expect("parses");
    blank_branch
        .validate()
        .expect("whitespace-only base_branch normalizes to default");

    let bad_gh: CreateFleetRepositoryRequest<'_> =
        serde_json::from_str(r#"{"provider":"github","repository":"a/b/c"}"#).expect("parses");
    bad_gh
        .validate()
        .expect_err("3-segment github repo refused");

    let good_gl: CreateFleetRepositoryRequest<'_> =
        serde_json::from_str(r#"{"provider":"gitlab","repository":"group/sub/proj"}"#)
            .expect("parses");
    good_gl.validate().expect("nested gitlab repo allowed");

    let bad_restriction: CreateAccessRestrictionRequest<'_> =
        serde_json::from_str(r#"{"name":"   "}"#).expect("parses");
    bad_restriction
        .validate()
        .expect_err("whitespace-only resource name refused");

    let bad_branch: CreateFleetRepositoryRequest<'_> = serde_json::from_str(
        r#"{"provider":"github","repository":"acme/app","base_branch":"--upload-pack=sh"}"#,
    )
    .expect("parses");
    bad_branch
        .validate()
        .expect_err("leading-dash branch refused");

    let lock_branch: CreateFleetRepositoryRequest<'_> = serde_json::from_str(
        r#"{"provider":"github","repository":"acme/app","base_branch":"release.lock"}"#,
    )
    .expect("parses");
    lock_branch
        .validate()
        .expect_err(".lock suffix branch refused");
}
