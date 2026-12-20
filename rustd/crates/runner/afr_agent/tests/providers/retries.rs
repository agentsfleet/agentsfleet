//! What a retried turn counts: the runner's own retry family, labelled with
//! the provider the turn reached and why it was sent again.

use af_providers::observe::labels::{Provider, RetryReason};
use afr_telemetry::labels::TurnOutcome;
use afr_telemetry::testing::{Recorded, Tally, scoped};

use afr_agent::ResultOutcome;

use super::support::wires::Wire;
use super::support::{Fake, engine, payload, run};

/// Every retry `recorded` holds, in order.
pub(super) fn all_retries(recorded: &[Recorded]) -> Vec<&Recorded> {
    recorded
        .iter()
        .filter(|entry| matches!(entry, Recorded::Retry(..)))
        .collect()
}

/// The retries `recorded` holds for `label` with `reason`.
pub(super) fn retries(recorded: &[Recorded], label: Provider, reason: RetryReason) -> usize {
    recorded
        .iter()
        .filter(|seen| **seen == Recorded::Retry(label, reason))
        .count()
}

/// The turns `recorded` holds for `label` ending with `outcome`.
pub(super) fn turns(recorded: &[Recorded], label: Provider, outcome: TurnOutcome) -> usize {
    recorded
        .iter()
        .filter(|seen| {
            matches!(seen, Recorded::Turn(provider, seen_outcome, _) if *provider == label && *seen_outcome == outcome)
        })
        .count()
}

/// A send that cannot connect is retried as a transport failure, with no
/// status to name a rate limit or a server error.
#[tokio::test]
async fn a_send_that_cannot_connect_is_retried_as_transport() {
    let wire = Wire::Messages;
    let mut fake = Fake::serve(Vec::new()).await;
    // Nothing listens on port 1, so every send is refused before it is sent.
    fake.base = "https://fake.provider.test:1".to_owned();
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture pins a public-shaped name to a closed local port to inject a transport refusal"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .resolve("fake.provider.test", "127.0.0.1:1".parse().unwrap())
        .retry(reqwest::retry::never())
        .build()
        .unwrap();
    fake.client = client;
    let provider = wire.provider();
    let held = payload(&provider, &[], "hello");
    let (tally, recorded) = Tally::new();

    let (output, _frames) = scoped(tally, run(&engine(&fake), &held)).await;

    assert!(matches!(output.result.outcome, ResultOutcome::Failed(_)));
    let recorded: Vec<Recorded> = recorded.try_iter().collect();
    let label = Provider::of(&provider);
    assert!(
        retries(&recorded, label, RetryReason::Transport) >= 1,
        "a refused connection is retried as transport: {recorded:?}"
    );
    assert_eq!(
        retries(&recorded, label, RetryReason::RateLimited)
            + retries(&recorded, label, RetryReason::ServerError),
        0,
        "and never as a status it never got"
    );
}
