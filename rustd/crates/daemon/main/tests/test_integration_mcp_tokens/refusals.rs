//! What a refused app is told: where to sign in, what more to ask for, or
//! nothing that would send it in a loop.

use afd_db::test_util::{TestDatabase, mint_id};
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{BOTH_SCOPES, RESOURCE, SERVED, get, list_fleets, refusal, token};
use crate::test_integration_cli_oauth_and_vault::sign_in::Harness;
use crate::test_integration_cli_oauth_and_vault::{LIVE_SUBJECT, SIGN_IN_SUBJECT};

/// Where every refusal that signing in can answer points.
const ASKS: &str = "resource_metadata=\"https://mcp.fixture.test/.well-known/oauth-protected-resource/mcp\", \
                    scope=\"fleet:read fleet:write\"";

/// The daemon for a person who holds what `like` does at the provider.
async fn daemon(like: &str, further: &[(&str, &str)]) -> Harness {
    let settings: Vec<_> = further.iter().copied().chain([SERVED]).collect();
    let subject = format!("{like}_{}", mint_id());
    Harness::start_as(TestDatabase::shared(), subject, &settings).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unsigned_call_is_pointed_at_discovery() {
    let daemon = daemon(SIGN_IN_SUBJECT, &[]).await;

    let refused = refusal(list_fleets(&daemon, None).await).await;
    assert_eq!(
        refused,
        (
            StatusCode::UNAUTHORIZED,
            "UZ-AUTH-002".to_owned(),
            Some(format!("Bearer {ASKS}")),
        )
    );

    for path in [
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
    ] {
        let found = get(&daemon, path).await;
        assert_eq!(found.status(), StatusCode::OK, "{path}");
        let document: Value = found.json().await.expect("a discovery document");
        assert_eq!(
            document,
            json!({
                "resource": RESOURCE,
                "authorization_servers": [daemon.provider],
                "scopes_supported": ["fleet:read", "fleet:write"],
                "bearer_methods_supported": ["header"],
                "resource_name": "agentsfleet",
            }),
            "{path}"
        );
    }
    daemon.shutdown().await;
}

/// An app renews its token when told where, as it first got one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_token_is_pointed_at_discovery() {
    let daemon = daemon(SIGN_IN_SUBJECT, &[]).await;
    let past = af_core::clock::now().as_second() - 60;
    let expired = json!({ "scope": BOTH_SCOPES, "exp": past });
    let bearer = token(&daemon, &json!(RESOURCE), &expired);

    let refused = refusal(list_fleets(&daemon, Some(&bearer)).await).await;

    assert_eq!(
        refused,
        (
            StatusCode::UNAUTHORIZED,
            "UZ-AUTH-003".to_owned(),
            Some(format!("Bearer {ASKS}")),
        )
    );
    daemon.shutdown().await;
}

/// The person can do both, so asking them again can help.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_without_scopes_is_challenged() {
    let daemon = daemon(SIGN_IN_SUBJECT, &[]).await;
    let bearer = token(&daemon, &json!(RESOURCE), &json!({}));

    let refused = refusal(list_fleets(&daemon, Some(&bearer)).await).await;

    assert_eq!(
        refused,
        (
            StatusCode::FORBIDDEN,
            "UZ-AUTH-022".to_owned(),
            Some(format!("Bearer error=\"insufficient_scope\", {ASKS}")),
        )
    );
    daemon.shutdown().await;
}

/// The person granted all they were asked for and holds neither scope, so
/// asking again would only send them round.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_without_the_scope_gets_no_challenge() {
    let daemon = daemon(LIVE_SUBJECT, &[]).await;
    let bearer = token(&daemon, &json!(RESOURCE), &json!({ "scope": BOTH_SCOPES }));

    let refused = refusal(list_fleets(&daemon, Some(&bearer)).await).await;

    assert_eq!(
        refused,
        (StatusCode::FORBIDDEN, "UZ-AUTH-022".to_owned(), None)
    );
    daemon.shutdown().await;
}

/// The token may well be good, so the app must keep it and try later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreachable_key_set_is_unavailable() {
    let nowhere = ("OIDC_JWKS_URL", "http://127.0.0.1:1/jwks.json");
    let daemon = daemon(SIGN_IN_SUBJECT, &[nowhere]).await;
    let bearer = token(&daemon, &json!(RESOURCE), &json!({ "scope": BOTH_SCOPES }));

    let refused = refusal(list_fleets(&daemon, Some(&bearer)).await).await;

    assert_eq!(
        refused,
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "UZ-AUTH-004".to_owned(),
            None,
        )
    );
    daemon.shutdown().await;
}
