#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use af_core::id::Uuid7;
use af_egress::Mint as _;

use super::{RunMint, mint};
use crate::client::Verb;
use crate::error;
use crate::test_support::{Answer, RUN_ID, drain, json, plane};

/// When every test mint stops working, as the daemon spells it.
const EXPIRES_AT: &str = "2026-10-18T06:00:00.099Z";

#[tokio::test]
async fn a_mint_names_the_run_and_never_prints_its_token() {
    let (plane, mut calls) =
        plane(|_call| json(&serde_json::json!({"token": "ghs_secret", "expires_at": EXPIRES_AT})));

    let minted = mint(
        &plane,
        &Uuid7::parse(RUN_ID).unwrap(),
        7,
        "github",
        Some("contents:read"),
    )
    .await
    .unwrap();

    assert_eq!(minted.expose(), "ghs_secret");
    assert_eq!(minted.expires_at().to_string(), EXPIRES_AT);
    assert!(!format!("{minted:?}").contains("ghs_secret"));
    let sent: serde_json::Value =
        serde_json::from_slice(&drain(&mut calls).remove(0).body.unwrap()).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"run_id": RUN_ID, "fencing_token": 7, "app": "github", "scope": "contents:read"})
    );
}

#[tokio::test]
async fn a_refused_mint_is_not_retried() {
    let (plane, mut calls) = plane(|_call| Answer::Fail(error::refused(Verb::Mint, 403, None)));

    let refused = mint(&plane, &Uuid7::parse(RUN_ID).unwrap(), 1, "github", None)
        .await
        .unwrap_err();

    assert!(!refused.is_retryable());
    assert_eq!(drain(&mut calls).len(), 1);
}

#[tokio::test]
async fn a_run_mint_hands_the_model_the_daemons_code_first() {
    let run_id = Uuid7::parse(RUN_ID).unwrap();
    let drift = af_core::error_code::ACCESS_RESTRICTED;
    let (plane, _calls) =
        plane(move |_call| Answer::Fail(error::refused(Verb::Mint, 403, Some(drift))));

    let refused = RunMint::new(&plane, &run_id, 1)
        .mint("github")
        .await
        .unwrap_err();

    assert_eq!(
        refused.detail(),
        "the credential could not be minted: UZ-ACCESS-001: the daemon refused the mint (403)"
    );
    assert_eq!(refused.code(), drift, "the daemon's code, kept");
}

#[tokio::test]
async fn a_run_mint_answers_the_minted_token() {
    let run_id = Uuid7::parse(RUN_ID).unwrap();
    let (plane, _calls) =
        plane(|_call| json(&serde_json::json!({"token": "ghs_secret", "expires_at": EXPIRES_AT})));

    let minted = RunMint::new(&plane, &run_id, 1)
        .mint("github")
        .await
        .unwrap();

    assert_eq!(
        (minted.expose(), minted.expires_at().to_string()),
        ("ghs_secret", EXPIRES_AT.to_owned())
    );
}

/// Builds the failure the fake daemon answers a mint with.
type Failure = fn() -> crate::Error;

#[tokio::test(start_paused = true)]
async fn a_run_mint_names_the_status_or_the_unreached_daemon() {
    let run_id = Uuid7::parse(RUN_ID).unwrap();
    let cases: [(Failure, &str); 2] = [
        (
            || error::refused(Verb::Mint, 403, None),
            "the credential could not be minted: the daemon refused the mint (403)",
        ),
        (
            || error::unavailable(Verb::Mint, 503),
            "the credential could not be minted: the daemon could not be reached to mint the \
             credential",
        ),
    ];

    for (failure, detail) in cases {
        let (plane, _calls) = plane(move |_call| Answer::Fail(failure()));
        let refused = RunMint::new(&plane, &run_id, 1)
            .mint("github")
            .await
            .unwrap_err();
        assert_eq!(refused.detail(), detail);
    }
}
