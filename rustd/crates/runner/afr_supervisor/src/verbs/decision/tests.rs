//! Real provider responses retain bounded refusal metadata without error-page content.

use super::*;
use crate::recovery::TestHttpsServer;
use af_wire::decision::{DecisionApi, DecisionCapabilities, DecisionProfile, DecisionRequest};
use af_wire::durable_task::DecisionRetryDelay;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use std::time::Duration;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ID: &str = "019f0000-0000-7000-8000-000000000001";
/// What a throttled call waits when its provider names no wait.
const WAIT: Duration = Duration::from_millis(250);

pub(super) fn client(server: &TestHttpsServer) -> TestResult<DecisionClient> {
    let mut endpoint = url::Url::parse(server.endpoint())?;
    endpoint.set_path("/v1/systemone");
    endpoint.set_query(None);
    let profile = garde::Unvalidated::new(DecisionProfile {
        model_id: ID.to_owned(),
        revision: "reviewed".to_owned(),
        api: DecisionApi::Typesafe,
        endpoint: endpoint.to_string(),
        model: "fixture-model".to_owned(),
        capabilities: DecisionCapabilities {
            noul: true,
            choice: true,
            score: true,
        },
        input_max_bytes: 24576,
    })
    .validate()?;
    Ok(DecisionClient::with_client(
        server.client(),
        profile,
        SecretString::new(["decision", "fixture", "credential"].join("-")),
    ))
}

fn request() -> TestResult<garde::Valid<DecisionRequest>> {
    let request: DecisionRequest = serde_json::from_value(serde_json::json!({
        "call_id":ID,"purpose":"goal","state":{"accepted_request":"Retain the reviewed repair"},
        "questions":[{"name":"matches","question":{"type":"noul","instructions":"Does the evidence match?",
            "criteria":{"true":"It matches","false":"It does not match"}}}]
    }))?;
    Ok(garde::Unvalidated::new(request).validate()?)
}

type StatusCase = (
    u16,
    Option<&'static str>,
    DecisionRetryDelay,
    Option<Duration>,
);

fn statuses() -> [StatusCase; 8] {
    [
        (408, None, DecisionRetryDelay::Unspecified, Some(WAIT)),
        (429, None, DecisionRetryDelay::Unspecified, Some(WAIT)),
        (
            429,
            Some("2"),
            DecisionRetryDelay::WithinBudget { milliseconds: 2000 },
            Some(Duration::from_secs(2)),
        ),
        (
            529,
            Some("0"),
            DecisionRetryDelay::WithinBudget { milliseconds: 0 },
            Some(Duration::ZERO),
        ),
        (
            429,
            Some("60"),
            DecisionRetryDelay::WithinBudget {
                milliseconds: 60_000,
            },
            Some(Duration::from_secs(60)),
        ),
        (
            529,
            Some("61"),
            DecisionRetryDelay::WithinBudget {
                milliseconds: 61_000,
            },
            Some(Duration::from_secs(61)),
        ),
        (500, Some("1"), DecisionRetryDelay::Unspecified, Some(WAIT)),
        (400, Some("1"), DecisionRetryDelay::Unspecified, None),
    ]
}

#[tokio::test]
async fn provider_status_and_retry_after_have_bounded_logical_retry_metadata() -> TestResult {
    for case in statuses() {
        assert_status(case).await?;
    }
    Ok(())
}

async fn assert_status((status, header, expected, retry): StatusCase) -> TestResult {
    let mut headers = HeaderMap::new();
    if let Some(header) = header {
        headers.insert("retry-after", HeaderValue::from_str(header)?);
    }
    let server = TestHttpsServer::with_headers(
        StatusCode::from_u16(status)?,
        b"private provider reply".to_vec(),
        false,
        headers,
    )
    .await?;
    let result = client(&server)?.evaluate(&request()?).await;
    let Err(failure) = result else {
        return Err("provider refusal was accepted".into());
    };
    assert!(!failure.decision_not_sent());
    assert!(!failure.to_string().contains("private provider reply"));
    let cause = unavailable(&failure);
    assert_eq!(
        cause,
        DecisionUnavailableCause::ProviderStatus {
            status,
            retry_delay: expected
        }
    );
    assert_eq!(
        retry_delay(&DecisionReceipt::Unknown { cause }, WAIT),
        retry
    );
    server.finish().await?;
    Ok(())
}

#[tokio::test]
async fn an_unusable_success_reply_is_unknown_and_never_qualifies_for_a_status_retry() -> TestResult
{
    let server = TestHttpsServer::with_headers(
        StatusCode::OK,
        b"incomplete private reply".to_vec(),
        false,
        HeaderMap::new(),
    )
    .await?;
    let result = client(&server)?.evaluate(&request()?).await;
    let Err(failure) = result else {
        return Err("unusable provider reply was accepted".into());
    };
    assert!(!failure.decision_not_sent());
    let cause = unavailable(&failure);
    assert_eq!(cause, DecisionUnavailableCause::Response);
    assert_eq!(retry_delay(&DecisionReceipt::Unknown { cause }, WAIT), None);
    server.finish().await?;
    Ok(())
}

#[test]
fn a_transient_transport_failure_retries_while_egress_denied_is_not_sent() {
    let transport = DecisionReceipt::Unknown {
        cause: DecisionUnavailableCause::Transport,
    };
    assert_eq!(retry_delay(&transport, WAIT), Some(WAIT));

    let egress_denied = af_providers::Error::lost(af_egress::BlockedAddress);
    assert!(
        egress_denied.decision_not_sent(),
        "egress-denied failures are preflight NotSent and must never retry as Transport"
    );
}

#[test]
fn a_provider_delay_past_the_budget_buys_no_retry() {
    let cause = DecisionUnavailableCause::ProviderStatus {
        status: 429,
        retry_delay: DecisionRetryDelay::TooLong,
    };
    assert_eq!(retry_delay(&DecisionReceipt::Unknown { cause }, WAIT), None);
}

#[tokio::test]
async fn physical_handles_expired_invalid_and_loopback_preflight_refusals() -> TestResult {
    let make_dispatch =
        |api: DecisionApi, expires_at: jiff::Timestamp| -> TestResult<DecisionDispatch<'static>> {
            let req = request()?.into_inner();
            Ok(DecisionDispatch {
                assessment_id: ID.to_owned(),
                attempt: 0,
                expires_at,
                api_key: std::borrow::Cow::Borrowed("fixture-key"),
                assignment: af_wire::decision::DecisionAssignment {
                    revision_id: ID.to_owned(),
                    profile: DecisionProfile {
                        model_id: ID.to_owned(),
                        revision: "reviewed".to_owned(),
                        api,
                        endpoint: "https://127.0.0.1:1/v1/systemone".to_owned(),
                        model: "fixture-model".to_owned(),
                        capabilities: DecisionCapabilities {
                            noul: true,
                            choice: true,
                            score: true,
                        },
                        input_max_bytes: 24576,
                    },
                    goal: af_wire::decision::GoalDecisionPolicy {
                        questions_revision: "dt-goal-v1".to_owned(),
                        statement_min_bps: 7000,
                        continue_action: af_wire::decision::DecisionThreshold {
                            probability_bps: 7000,
                            confidence_bps: 7000,
                        },
                        wait: af_wire::decision::DecisionThreshold {
                            probability_bps: 7000,
                            confidence_bps: 7000,
                        },
                    },
                },
                request: req,
            })
        };

    for api in [
        DecisionApi::Typesafe,
        DecisionApi::Openai,
        DecisionApi::Perplexity,
        DecisionApi::Cloudflare,
    ] {
        let d = make_dispatch(api, af_core::clock::now())?;
        assert!(progress_of(ID, &d).provider.is_some());
    }

    let stop = tokio_util::sync::CancellationToken::new();
    let pool = std::sync::OnceLock::new();
    let timeouts = DecisionTimeouts::DEFAULT;
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));

    // Already expired -> NotSent::Preflight.
    let expired = physical(
        &pool,
        make_dispatch(DecisionApi::Typesafe, af_core::clock::now())?,
        timeouts,
        &stop,
    )
    .await;
    assert!(matches!(expired, DecisionReceipt::NotSent { .. }));

    // Invalid profile (empty model) -> NotSent::Preflight.
    let mut bad_profile = make_dispatch(DecisionApi::Typesafe, future)?;
    bad_profile.assignment.profile.model.clear();
    assert!(matches!(
        physical(&pool, bad_profile, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    // Invalid request (empty questions) -> NotSent::Preflight.
    let mut bad_req = make_dispatch(DecisionApi::Typesafe, future)?;
    bad_req.request.questions.clear();
    assert!(matches!(
        physical(&pool, bad_req, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    // Loopback endpoint refused by SSRF preflight -> NotSent::Preflight (initializes pool),
    // and a second call reuses the initialized pooled client.
    for _ in 0..2 {
        let refused_loopback = physical(
            &pool,
            make_dispatch(DecisionApi::Typesafe, future)?,
            timeouts,
            &stop,
        )
        .await;
        assert!(matches!(
            refused_loopback,
            DecisionReceipt::NotSent {
                cause: DecisionNotSentCause::Preflight
            }
        ));
    }
    assert!(pool.get().is_some());

    Ok(())
}

#[tokio::test]
async fn execute_call_covers_success_preflight_timeout_and_cancellation() -> TestResult {
    let ok_body =
        br#"{"model":"fixture-model","usage":{"input_tokens":10,"output_tokens":5},"answers":{}}"#;
    let server =
        TestHttpsServer::with_headers(StatusCode::OK, ok_body.to_vec(), false, HeaderMap::new())
            .await?;
    let stop = tokio_util::sync::CancellationToken::new();
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));
    let ok = execute_call(client(&server)?, request()?, future, &stop).await;
    assert!(matches!(ok, DecisionReceipt::Provider { .. }));

    let pre_cancelled = tokio_util::sync::CancellationToken::new();
    pre_cancelled.cancel();
    let preflight = execute_call(client(&server)?, request()?, future, &pre_cancelled).await;
    assert!(matches!(
        preflight,
        DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight
        }
    ));
    server.finish().await?;

    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let silent_addr = silent.local_addr()?;
    let stall_profile = garde::Unvalidated::new(evaluate_tests::sample_profile(format!(
        "https://stall.example.test:{}/v1/systemone",
        silent_addr.port()
    )))
    .validate()?;
    #[expect(
        clippy::disallowed_methods,
        reason = "unit test pins synthetic hostname to silent loopback listener"
    )]
    let http = reqwest::Client::builder()
        .no_proxy()
        .resolve("stall.example.test", silent_addr)
        .build()?;
    let stall_client = || {
        DecisionClient::with_client(
            http.clone(),
            stall_profile.clone(),
            SecretString::new("fixture-key".to_owned()),
        )
    };
    let soon = af_core::clock::after(af_core::clock::now(), Duration::from_millis(30));
    assert!(matches!(
        execute_call(stall_client(), request()?, soon, &stop).await,
        DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::Timeout
        }
    ));
    let mid_stop = tokio_util::sync::CancellationToken::new();
    let cancel_soon = mid_stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_soon.cancel();
    });
    assert!(matches!(
        execute_call(stall_client(), request()?, future, &mid_stop).await,
        DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::Transport
        }
    ));
    drop(silent);
    Ok(())
}

// Value: protects=a provider asking for slower traffic is given longer each
// time, and a check still ends inside its own time; fails_when=the waits stay
// flat, or a sixth send is waited for; seam=the waits one check is given.
#[test]
fn the_waits_between_sends_double_and_end_with_the_last_send() {
    let given: Vec<Duration> = waits().collect();

    assert_eq!(given.len(), 4, "five sends, a wait between each two");
    for (wait, least) in given.iter().zip([1, 2, 4, 8]) {
        let bounds = Duration::from_secs(least)..=Duration::from_secs(2 * least);
        assert!(bounds.contains(wait), "{given:?}");
    }
    let whole: Duration = given.iter().sum();
    assert!(whole < af_wire::durable_task::DECISION_TIME);
}
