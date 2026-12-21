use af_core::clock::FixedClock;
use reqwest::header::AUTHORIZATION;
use serde_json::json;

use super::Egress;
use crate::error::raise;
use crate::fixture::{
    BRANCH, ELASTIC, GITHUB, GRAFANA, GRAFANA_TOKEN, RUN_ID, START, Shown, TOKEN_LIFETIME, policy,
    shown,
};
use crate::policy::Draft;
use crate::sign_in::SignInChoice;
use crate::testing::CountingMint;

pub(super) const MINTED: &str = "ghs_minted_token";
pub(super) const REFS: &str = "https://api.github.com/repos/acme/widgets/git/refs";
const POST: &str = "POST";
const PULLS: &str = "https://api.github.com/repos/acme/widgets/pulls";
const ISSUE_COMMENTS: &str = "https://api.github.com/repos/owner/repo/issues/1/comments";

pub(super) fn post(url: &str, body: &str) -> Draft {
    Draft {
        method: POST.to_owned(),
        url: url.to_owned(),
        headers: Vec::new(),
        body: Some(body.to_owned()),
        sign_in: SignInChoice::Automatic,
    }
}

pub(super) fn get(url: &str) -> Draft {
    Draft {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: Vec::new(),
        body: None,
        sign_in: SignInChoice::Automatic,
    }
}

/// What `draft` is refused with under the `ci-repairer`-shaped policy, or the
/// `Authorization` it would carry.
async fn prepare(draft: Draft) -> Result<String, Shown> {
    let policy = policy();
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);
    egress
        .prepare(draft)
        .await
        .map(|outbound| {
            let authorization = outbound.headers().get(AUTHORIZATION);
            if let Some(value) = authorization {
                assert!(value.is_sensitive());
            }
            authorization
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        })
        .map_err(|error| shown(&error))
}

#[tokio::test]
async fn should_attach_the_one_sign_in_for_the_host() {
    let header = prepare(get(&format!("https://{GRAFANA}/api/health"))).await;
    assert_eq!(header, Ok(format!("Bearer {GRAFANA_TOKEN}")));
}

#[tokio::test]
async fn should_send_no_credential_to_a_host_without_a_sign_in() {
    let header = prepare(get("https://unclaimed.example/public")).await;
    assert_eq!(header, Ok(String::new()));
}

#[tokio::test]
async fn should_send_basic_and_custom_header_sign_ins() -> Result<(), Box<dyn std::error::Error>> {
    let mut policy = policy();
    if let Some(map) = policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert(
            "jira-basic".to_owned(),
            json!({"username": "ops", "password": "secret-password", "host": "basic.example"}),
        );
    }
    let clock = FixedClock::at(START);
    let mint = CountingMint::never();
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);

    let basic = egress
        .prepare(get("https://basic.example/rest/api"))
        .await?;
    // Standard base64 of "ops:secret-password".
    let expected_pair = "b3BzOnNlY3JldC1wYXNzd29yZA==";
    let auth = basic
        .headers()
        .get(AUTHORIZATION)
        .ok_or("missing Authorization header")?;
    assert!(auth.is_sensitive());
    assert_eq!(
        auth.to_str().ok(),
        Some(format!("Basic {expected_pair}").as_str())
    );

    let custom = egress
        .prepare(get(&format!("https://{ELASTIC}/_search")))
        .await?;
    let api_key = custom
        .headers()
        .get("x-api-key")
        .ok_or("missing X-API-Key header")?;
    assert!(api_key.is_sensitive());
    assert_eq!(api_key.to_str().ok(), Some("es_live_key"));
    assert!(custom.headers().get(AUTHORIZATION).is_none());
    Ok(())
}

#[tokio::test]
async fn should_mask_derived_and_header_values_in_an_echo() {
    let mut policy = policy();
    if let Some(map) = policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert(
            "jira-basic".to_owned(),
            json!({"username": "ops", "password": "secret-password", "host": "basic.example"}),
        );
    }
    let clock = FixedClock::at(START);
    let mint = CountingMint::never();
    let egress = Egress::new(RUN_ID, &policy, &mint, &clock);
    let pair = "b3BzOnNlY3JldC1wYXNzd29yZA==";
    let echoed = format!("Authorization: Basic {pair}\nX-API-Key: es_live_key\n");

    let masked = egress.mask(&echoed);
    assert!(
        !masked.contains(pair),
        "derived basic pair leaked: {masked}"
    );
    assert!(
        !masked.contains("es_live_key"),
        "header value leaked: {masked}"
    );
    assert!(masked.contains("«secret:jira-basic.basic»"), "{masked}");
    assert!(
        masked.contains("«secret:elastic.headers.x-api-key»"),
        "{masked}"
    );
}

#[tokio::test]
async fn should_attach_a_minted_bearer_on_each_allowed_host() -> crate::Result<()> {
    let policy = policy();
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);

    for url in [
        "https://api.github.com/user",
        "https://api.github.com/repos/acme/widgets",
        "https://uploads.github.com/repos/acme/widgets/releases",
    ] {
        let out = egress.prepare(get(url)).await?;
        assert_eq!(
            out.headers()
                .get(AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
            Some(format!("Bearer {MINTED}").as_str()),
            "{url}"
        );
    }
    assert_eq!(mint.asked(), 1, "minted once across allowed hosts");

    let other = egress.prepare(get("https://other.example/data")).await?;
    assert!(other.headers().get(AUTHORIZATION).is_none());
    Ok(())
}

#[tokio::test]
async fn should_admit_github_comment_post_without_origin_rules() {
    let comment = r#"{"body":"LGTM from fleet"}"#;
    assert_eq!(
        prepare(post(ISSUE_COMMENTS, comment)).await,
        Ok(format!("Bearer {MINTED}"))
    );
}

#[tokio::test]
async fn should_allow_minted_token_without_origin_policy() {
    let named = format!(r#"{{"ref":"refs/heads/{BRANCH}","sha":"abc"}}"#);
    assert_eq!(
        prepare(post(REFS, &named)).await,
        Ok(format!("Bearer {MINTED}"))
    );
    assert_eq!(
        prepare(post(PULLS, r#"{"head":"main","base":"dev","draft":false}"#)).await,
        Ok(format!("Bearer {MINTED}"))
    );
}

#[tokio::test]
async fn should_refuse_a_header_http_cannot_carry() {
    let mut draft = post(REFS, "{}");
    draft.headers = vec![("Bad Header".to_owned(), "x".to_owned())];
    draft.body = Some(format!(r#"{{"ref":"refs/heads/{BRANCH}"}}"#));

    assert_eq!(
        prepare(draft).await.err(),
        Some(shown(&raise::invalid_header("Bad Header")))
    );
}

#[tokio::test]
async fn should_allow_nothing_through_a_closed_guard() {
    let mut closed = crate::testing::closed();

    let refused = closed
        .prepare(post(PULLS, "{}"))
        .await
        .err()
        .as_ref()
        .map(shown);

    assert_eq!(refused, Some(shown(&raise::host_not_allowed(GITHUB))));
}

#[tokio::test]
async fn should_print_no_secret_in_its_debug_after_a_mint() {
    let policy = policy();
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);
    let named = format!(r#"{{"ref":"refs/heads/{BRANCH}","sha":"abc"}}"#);
    let prepared = egress.prepare(post(REFS, &named)).await;

    let printed = format!("{egress:?} {prepared:?}");

    assert_eq!(mint.asked(), 1);
    for secret in [MINTED, GRAFANA_TOKEN, "es_live_key"] {
        assert!(!printed.contains(secret), "{secret} printed in {printed}");
    }
}

#[tokio::test]
async fn should_refuse_a_header_value_http_cannot_carry() {
    let mut draft = post(REFS, &format!(r#"{{"ref":"refs/heads/{BRANCH}"}}"#));
    draft.headers = vec![("X-Note".to_owned(), "line\nbreak".to_owned())];

    assert_eq!(
        prepare(draft).await.err(),
        Some(shown(&raise::invalid_header("X-Note")))
    );
}
