#![expect(
    clippy::expect_used,
    reason = "test target: a missing fixture or forge is a broken test"
)]

use base64::Engine as _;

use super::{Forges, GitForge, GitHub, GitLab};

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
    for bad in [
        "file:///etc/passwd",
        "http://git.acme.internal",
        "https://",
        "https:///etc/passwd",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://169.254.169.254/",
        "https://localhost/",
        "https://localhost./",
        "https://git.localhost/",
        "https://git.localhost./",
        "https://user:pass@git.acme.internal/",
        "https://git.acme.internal/?q=1",
        "https://git.acme.internal/#frag",
        "https://git.acme.internal/\n",
    ] {
        assert!(
            super::super::resolve_origin(None, Some(bad), gitlab).is_err(),
            "must reject {bad}"
        );
    }
    assert_eq!(
        super::super::resolve_origin(None, Some("https://git.acme.internal/subpath"), gitlab)
            .expect("https origin with subpath"),
        "https://git.acme.internal/subpath/"
    );
}

#[test]
fn the_header_is_basic_credentials_for_the_forge_token_user() {
    let gh = GitHub.authorization_header("t0k3n");
    let encoded = gh.strip_prefix("Authorization: Basic ").expect("basic");
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("base64");
    assert_eq!(decoded, b"x-access-token:t0k3n");

    let gl = GitLab.authorization_header("glpat");
    let gl_encoded = gl.strip_prefix("Authorization: Basic ").expect("basic");
    let gl_decoded = base64::engine::general_purpose::STANDARD
        .decode(gl_encoded)
        .expect("base64");
    assert_eq!(gl_decoded, b"oauth2:glpat");
}

#[tokio::test]
async fn rotated_origin_replaces_cached_mirror_and_nested_gitlab_subgroup_checks_out() {
    use std::fs;
    use tokio_util::sync::CancellationToken;

    use crate::test_support::{FIXTURE_BRANCH, commit, git, repository};

    let root = tempfile::tempdir().expect("tempdir");
    let origin_a = root.path().join("origin_a");
    let origin_b = root.path().join("origin_b");
    let repo_a = origin_a.join("group/sub/svc.git");
    let repo_b = origin_b.join("group/sub/svc.git");
    repository(&repo_a);
    repository(&repo_b);
    commit(&repo_b, "README.md", "from rotated origin");

    let mirrors_dir = root.path().join("mirrors");
    let req = super::super::Request {
        scope: "ws_1",
        checkout: afr_tools::sandbox::Checkout {
            provider: "gitlab",
            origin: None,
            repository: "group/sub/svc",
            owner: "group/sub",
            name: "svc",
            base: Some(FIXTURE_BRANCH),
        },
        token: "tok",
        expected_head: None,
    };

    let ws_a = root.path().join("ws_a");
    fs::create_dir_all(&ws_a).expect("ws_a");
    let mirrors_a = super::super::Mirrors::new(
        mirrors_dir.clone(),
        format!("file://{}/", origin_a.display()),
    );
    let first = mirrors_a
        .check_out(req, &ws_a, &CancellationToken::new())
        .await
        .expect("first clone");
    assert_eq!(first, super::super::Fetched::Cloned);
    assert!(
        mirrors_dir.join("ws_1/gitlab/group/sub/svc.git").is_dir(),
        "nested subgroup mirror path must join segments"
    );

    let ws_b = root.path().join("ws_b");
    fs::create_dir_all(&ws_b).expect("ws_b");
    let mirrors_b =
        super::super::Mirrors::new(mirrors_dir, format!("file://{}/", origin_b.display()));
    let second = mirrors_b
        .check_out(req, &ws_b, &CancellationToken::new())
        .await
        .expect("reclone from rotated origin");
    assert_eq!(second, super::super::Fetched::Cloned);
    assert_eq!(
        fs::read_to_string(ws_b.join("svc/README.md")).expect("readme"),
        "from rotated origin"
    );
    assert_eq!(
        git(&ws_b.join("svc"), &["config", "remote.origin.url"]),
        format!("file://{}/group/sub/svc.git", origin_b.display())
    );
}
