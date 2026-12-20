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

const MINTED: &str = "ghs_minted_token";
const REFS: &str = "https://api.github.com/repos/acme/widgets/git/refs";
const POST: &str = "POST";
const PULLS: &str = "https://api.github.com/repos/acme/widgets/pulls";
const ISSUE_COMMENTS: &str = "https://api.github.com/repos/owner/repo/issues/1/comments";

fn post(url: &str, body: &str) -> Draft {
    Draft {
        method: POST.to_owned(),
        url: url.to_owned(),
        headers: Vec::new(),
        body: Some(body.to_owned()),
        sign_in: SignInChoice::Automatic,
    }
}

fn get(url: &str) -> Draft {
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

#[test]
fn fallback_mask_never_fails_open_for_static_secrets_or_basic_auth()
-> Result<(), Box<dyn std::error::Error>> {
    let mut policy = policy();
    policy.secrets_map = Some(serde_json::json!({
        "grafana": { "token": GRAFANA_TOKEN, "host": "randy.grafana.net" },
        "basic-app": { "username": "alice", "password": "pw-value", "host": "basic.example.test" },
        "hdr-app": { "headers": { "X-Api-Key": "hdr-secret-99" }, "host": "hdr.example.test" }
    }));
    let basic_json = serde_json::json!({"username": "alice", "password": "pw-value"});
    let basic_obj = basic_json.as_object().ok_or("basic object")?;
    let derived = af_secrets::SignIn::parse(basic_obj)
        .map_err(af_secrets::sign_in::Refusal::detail)?
        .derived()
        .pop()
        .ok_or("derived basic")?
        .1;
    let raw = format!(
        "api={} tok={GRAFANA_TOKEN} basic={} hdr=hdr-secret-99 nul=\0",
        policy.api_key,
        derived.as_str()
    );
    let masked = super::fallback_mask(&policy, &raw);
    for leaked in [
        policy.api_key.as_ref(),
        GRAFANA_TOKEN,
        "alice",
        "pw-value",
        derived.as_str(),
        "hdr-secret-99",
        "\0",
    ] {
        assert!(!masked.contains(leaked), "leaked `{leaked}` in `{masked}`");
    }
    assert!(masked.contains("«secret:llm.api_key»"));
    assert!(masked.contains("«secret:grafana.token»"));
    assert!(masked.contains("«secret:basic-app.basic»"));
    assert!(masked.contains("«secret:hdr-app.headers.x-api-key»"));

    let mut empty_policy = policy;
    empty_policy.api_key = "".into();
    empty_policy.secrets_map = Some(serde_json::json!({"empty": {"token": ""}}));
    assert_eq!(super::fallback_mask(&empty_policy, "plain"), "plain");
    Ok(())
}

#[tokio::test]
async fn mask_combines_minted_and_static_and_caller_auth_header_is_sensitive()
-> Result<(), Box<dyn std::error::Error>> {
    let mut policy = policy();
    policy.mintable.push(af_wire::policy::Mintable {
        name: "bad-host".into(),
        integration: "github".into(),
        allowed_hosts: vec!["".into()],
    });
    if let Some(map) = policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert("not-an-object".to_owned(), json!(42));
    }
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);

    let named = format!(r#"{{"ref":"refs/heads/{BRANCH}","sha":"abc"}}"#);
    let _prepared = egress.prepare(post(REFS, &named)).await?;
    let combined = format!("minted={MINTED} static={GRAFANA_TOKEN}");
    let both = egress.mask(&combined);
    assert!(!both.contains(MINTED) && !both.contains(GRAFANA_TOKEN));
    let text_mask = egress.text_mask();
    let tm_both = text_mask.mask(&combined);
    assert!(!tm_both.contains(MINTED) && !tm_both.contains(GRAFANA_TOKEN));
    egress.static_scrub = None;
    let fallback = egress.mask(&combined);
    assert!(!fallback.contains(MINTED) && !fallback.contains(GRAFANA_TOKEN));
    assert!(!egress.text_mask().mask(&combined).contains(MINTED));

    let mut caller_auth = get("https://unclaimed.example/public");
    caller_auth
        .headers
        .push(("Authorization".to_owned(), "Bearer caller-tok".to_owned()));
    let outbound = egress.prepare(caller_auth).await?;
    assert!(
        outbound
            .headers()
            .get(AUTHORIZATION)
            .is_some_and(reqwest::header::HeaderValue::is_sensitive)
    );
    Ok(())
}
