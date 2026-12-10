use af_core::clock::FixedClock;
use reqwest::header::AUTHORIZATION;

use super::Egress;
use crate::error::raise;
use crate::fixture::{
    BRANCH, GITHUB, GRAFANA_TOKEN, PUSHOVER_TOKEN, PUSHOVER_USER, RUN_ID, START, Shown,
    TOKEN_LIFETIME, policy, shown,
};
use crate::policy::{Draft, Placement};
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
        headers: vec![(
            "Authorization".to_owned(),
            "Bearer ${secrets.github.token}".to_owned(),
        )],
        body: Some(body.to_owned()),
        placement: Placement::Authorization,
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
            assert!(authorization.is_some_and(reqwest::header::HeaderValue::is_sensitive));
            authorization
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        })
        .map_err(|error| shown(&error))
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
    for secret in [
        MINTED,
        GRAFANA_TOKEN,
        PUSHOVER_TOKEN,
        PUSHOVER_USER,
        "es_live_key",
    ] {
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
