//! Output masking and fail-closed fallback proofs for `Egress` and `TextMask`.

use af_core::clock::FixedClock;
use reqwest::header::AUTHORIZATION;
use serde_json::json;

use super::Egress;
use super::tests::{MINTED, REFS, get, post};
use crate::fixture::{BRANCH, GRAFANA_TOKEN, RUN_ID, START, TOKEN_LIFETIME, policy};
use crate::testing::CountingMint;

#[test]
fn fallback_mask_never_fails_open_for_run_credentials_or_basic_auth()
-> Result<(), Box<dyn std::error::Error>> {
    let mut policy = policy();
    policy.secrets_map = Some(json!({
        "grafana": { "token": GRAFANA_TOKEN, "host": "randy.grafana.net" },
        "basic-app": { "username": "alice", "password": "pw-value", "host": "basic.example.test" },
        "hdr-app": { "headers": { "X-Api-Key": "hdr-secret-99" }, "host": "hdr.example.test" }
    }));
    let basic_json = json!({"username": "alice", "password": "pw-value"});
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
    Ok(())
}

#[test]
fn fallback_mask_is_single_pass_and_handles_empty_policies() {
    let mut empty_policy = policy();
    empty_policy.api_key = "".into();
    empty_policy.secrets_map = Some(json!({"empty": {"token": ""}}));
    assert_eq!(super::fallback_mask(&empty_policy, "plain"), "plain");

    let mut colliding = empty_policy;
    colliding.secrets_map = Some(json!({
        "a": { "token": "secret-val" },
        "b": { "token": "secret" }
    }));
    let single_pass = super::fallback_mask(&colliding, "x=secret-val");
    assert_eq!(
        single_pass, "x=«secret:a.token»",
        "fallback_mask must not re-mask its own emitted marker"
    );
    assert_eq!(
        super::fallback_mask(&colliding, &single_pass),
        "x=«secret:a.token»",
        "repeated fallback_mask pass must preserve own markers idempotently"
    );
    assert_eq!(
        super::fallback_mask(&colliding, "minted=«secret:github.token»"),
        "minted=«secret:github.token»",
        "fallback_mask must preserve minted markers emitted earlier in the pipeline"
    );
    let mut guillemet = colliding;
    guillemet.secrets_map = Some(json!({ "c": { "token": "token»" } }));
    assert_eq!(
        super::fallback_mask(&guillemet, "suffix=token»"),
        "suffix=«secret:c.token»",
        "fallback_mask must still mask secrets containing a closing guillemet"
    );
}

#[tokio::test]
async fn text_mask_and_egress_never_fail_open_without_compiled_scrub()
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
    let tm = egress.text_mask();
    assert!(!egress.mask(&combined).contains(MINTED));
    assert!(!tm.mask(&combined).contains(GRAFANA_TOKEN));
    assert_eq!(
        tm.mask(&format!("only={MINTED}")),
        "only=«secret:github.token»"
    );
    assert_eq!(tm.mask_owned("plain text".to_owned()), "plain text");
    assert_eq!(
        tm.mask_owned(format!("tok={GRAFANA_TOKEN}")),
        "tok=«secret:grafana.token»"
    );

    egress.credential_scrub = None;
    let tm_fallback = egress.text_mask();
    let tm_masked = tm_fallback.mask(&combined);
    assert!(!tm_masked.contains(MINTED) && !tm_masked.contains(GRAFANA_TOKEN));
    assert_eq!(
        tm_fallback.mask(tm_masked.as_ref()),
        tm_masked,
        "TextMask fallback must stay idempotent across repeated masking"
    );
    assert!(!format!("{tm_fallback:?}").contains(GRAFANA_TOKEN));
    Ok(())
}

#[tokio::test]
async fn caller_authorization_header_is_marked_sensitive() -> Result<(), Box<dyn std::error::Error>>
{
    let policy = policy();
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut egress = Egress::new(RUN_ID, &policy, &mint, &clock);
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
