//! Preflight refusals and pooled HTTP client initialization for decision dispatches.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_wire::decision::{DecisionApi, DecisionCapabilities, DecisionProfile};

use super::tests::{ID, request};
use super::*;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn loopback_dispatch(
    api: DecisionApi,
    expires_at: jiff::Timestamp,
) -> TestResult<DecisionDispatch<'static>> {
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
}

#[tokio::test]
async fn physical_refuses_expired_and_invalid_dispatches_before_pooling() -> TestResult {
    for api in [
        DecisionApi::Typesafe,
        DecisionApi::Openai,
        DecisionApi::Perplexity,
        DecisionApi::Cloudflare,
    ] {
        let dispatch = loopback_dispatch(api, af_core::clock::now())?;
        assert!(progress_of(ID, &dispatch).provider.is_some());
    }

    let stop = tokio_util::sync::CancellationToken::new();
    let pool = OnceLock::new();
    let timeouts = DecisionTimeouts::DEFAULT;
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));

    let expired = loopback_dispatch(DecisionApi::Typesafe, af_core::clock::now())?;
    assert!(matches!(
        physical(&pool, expired, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    let mut bad_profile = loopback_dispatch(DecisionApi::Typesafe, future)?;
    bad_profile.assignment.profile.model.clear();
    assert!(matches!(
        physical(&pool, bad_profile, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));

    let mut bad_req = loopback_dispatch(DecisionApi::Typesafe, future)?;
    bad_req.request.questions.clear();
    assert!(matches!(
        physical(&pool, bad_req, timeouts, &stop).await,
        DecisionReceipt::NotSent { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn physical_refuses_loopback_and_initializes_the_shared_pool_once() -> TestResult {
    let stop = tokio_util::sync::CancellationToken::new();
    let pool = OnceLock::new();
    let timeouts = DecisionTimeouts::DEFAULT;
    let future = af_core::clock::after(af_core::clock::now(), Duration::from_secs(5));

    for _ in 0..2 {
        let dispatch = loopback_dispatch(DecisionApi::Typesafe, future)?;
        let receipt = physical(&pool, dispatch, timeouts, &stop).await;
        assert!(matches!(
            receipt,
            DecisionReceipt::NotSent {
                cause: DecisionNotSentCause::Preflight
            }
        ));
    }
    assert!(pool.get().is_some());
    Ok(())
}

#[tokio::test]
async fn pooled_http_returns_one_shared_client_under_concurrent_init() -> TestResult {
    let pool = Arc::new(OnceLock::new());
    let barrier = Arc::new(tokio::sync::Barrier::new(4));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let pool = Arc::clone(&pool);
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            pooled_http(&pool, Duration::from_secs(5))
        }));
    }
    for task in tasks {
        task.await??;
    }
    assert!(pool.get().is_some());
    Ok(())
}
