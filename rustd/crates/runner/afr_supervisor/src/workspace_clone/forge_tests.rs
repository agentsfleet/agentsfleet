#![expect(
    clippy::expect_used,
    reason = "test target: a missing fixture or forge is a broken test"
)]

use super::{Forges, GitForge};

struct CodeStorage;

impl GitForge for CodeStorage {
    fn provider(&self) -> &'static str {
        "code.storage"
    }

    fn origin(&self) -> &'static str {
        "https://code.storage/"
    }

    fn token_user(&self) -> &'static str {
        "bearer"
    }

    fn remote_url(&self, origin: &str, repository: &str) -> String {
        format!("{origin}{repository}")
    }

    fn authorization_header(&self, token: &str) -> zeroize::Zeroizing<String> {
        zeroize::Zeroizing::new(format!("Authorization: Bearer {token}"))
    }
}

#[test]
fn shipped_forges_resolve_github_and_gitlab_case_insensitively() {
    let github = Forges::SHIPPED.resolve("GitHub").expect("github");
    assert_eq!(github.provider(), "github");
    assert_eq!(github.origin(), "https://github.com/");
    assert_eq!(github.token_user(), "x-access-token");
    assert_eq!(
        github.remote_url(github.origin(), "acme/app"),
        "https://github.com/acme/app.git"
    );

    let gitlab = Forges::SHIPPED.resolve("gitlab").expect("gitlab");
    assert_eq!(gitlab.provider(), "gitlab");
    assert_eq!(gitlab.origin(), "https://gitlab.com/");
    assert_eq!(gitlab.token_user(), "oauth2");
    assert_eq!(
        gitlab.remote_url(gitlab.origin(), "group/svc"),
        "https://gitlab.com/group/svc.git"
    );

    assert!(Forges::SHIPPED.resolve("unknown").is_none());
}

#[test]
fn custom_forge_registers_through_trait_without_editing_mirrors() {
    static CUSTOM: [&dyn GitForge; 1] = [&CodeStorage];
    let registry = Forges::new(&CUSTOM);
    let forge = registry.resolve("code.storage").expect("custom forge");
    assert_eq!(
        forge.remote_url(forge.origin(), "team/repo"),
        "https://code.storage/team/repo"
    );
    assert_eq!(
        forge.authorization_header("tok").as_str(),
        "Authorization: Bearer tok"
    );
    assert!(format!("{registry:?}").contains("code.storage"));
}

#[tokio::test]
async fn mirrors_shipped_refuses_unsupported_provider() {
    let root = tempfile::tempdir().expect("tempdir");
    let mirrors = super::super::Mirrors::shipped(root.path().join("mirrors"));
    let err = mirrors
        .check_out(
            super::super::Request {
                scope: "ws_1",
                checkout: afr_tools::sandbox::Checkout {
                    provider: "unknown-forge",
                    origin: None,
                    repository: "acme/app",
                    owner: "acme",
                    name: "app",
                    base: None,
                },
                token: "tok",
                expected_head: None,
            },
            root.path(),
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .expect_err("unknown provider must fail closed");
    assert!(
        err.to_string().contains("unsupported git provider"),
        "{err}"
    );
}

#[test]
fn resolve_origin_prefers_connector_https_url_over_forge_default_and_rejects_non_https() {
    let gitlab = Forges::SHIPPED.resolve("gitlab").expect("gitlab");
    assert_eq!(
        super::super::resolve_origin(None, Some("https://git.acme.internal"), gitlab)
            .expect("dynamic https origin"),
        "https://git.acme.internal/"
    );
    assert_eq!(
        super::super::resolve_origin(None, Some("https://git.acme.internal/"), gitlab)
            .expect("dynamic https origin with slash"),
        "https://git.acme.internal/"
    );
    assert_eq!(
        super::super::resolve_origin(None, None, gitlab).expect("default origin"),
        "https://gitlab.com/"
    );
    assert_eq!(
        super::super::resolve_origin(
            Some("file:///tmp/fixture/"),
            Some("https://git.acme.internal"),
            gitlab,
        )
        .expect("test override wins"),
        "file:///tmp/fixture/"
    );
    for bad in ["file:///etc/passwd", "http://git.acme.internal", "https://"] {
        assert!(
            super::super::resolve_origin(None, Some(bad), gitlab).is_err(),
            "must reject {bad}"
        );
    }
}
