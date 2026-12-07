//! The scheduler's answer to a push, read as the reconciler records it.

#![allow(
    clippy::expect_used,
    reason = "test target: an answer the case expects to be read should fail the test loudly"
)]

use super::{QStash, confirmed};
use crate::error::detail::UPSTREAM_UNAVAILABLE;

/// The id a push sent, as `upstream_id` writes one.
const SENT: &str = "fleet-schedule-019329c5-0000-7000-8000-0000000000de";

/// An answer naming `id`, as the scheduler writes one.
fn answer(id: &str) -> String {
    format!(r#"{{"scheduleId":"{id}"}}"#)
}

#[test]
fn an_answer_naming_the_sent_id_is_the_registration() {
    let registered = confirmed(SENT.to_owned(), &answer(SENT))
        .expect("the scheduler filed the schedule under the id sent");

    assert_eq!(registered.schedule_id, SENT);
}

#[test]
fn an_answer_naming_an_id_the_scheduler_chose_is_refused() {
    // What a push whose id header never reached the scheduler gets back.
    let refused = confirmed(SENT.to_owned(), &answer("scd_62RMNMs9teSq1WGniPfFHCTKUyg7"))
        .expect_err("an id the scheduler chose must not be recorded as this schedule's");

    assert_eq!(refused.detail(), UPSTREAM_UNAVAILABLE);
    assert!(
        !refused.is_retryable(),
        "the scheduler answered; sending the same push again cannot change its answer"
    );
}

#[test]
fn an_answer_naming_another_schedule_of_this_daemon_is_refused() {
    let other = "fleet-schedule-019329c5-0000-7000-8000-0000000000df";

    confirmed(SENT.to_owned(), &answer(other))
        .expect_err("another schedule's id must not be recorded as this one's");
}

#[test]
fn an_answer_that_is_not_the_scheduler_shape_is_refused() {
    confirmed(SENT.to_owned(), "<html>gateway</html>")
        .expect_err("a page that is not JSON confirms nothing");
    confirmed(SENT.to_owned(), r#"{"id":"fleet-schedule-x"}"#)
        .expect_err("JSON without the scheduler's id field confirms nothing");
}

#[test]
fn the_waits_between_three_attempts_add_up_to_at_most_one_point_two_seconds() {
    // Jitter can stretch a wait to twice its delay: the first 200ms delay to
    // 400ms, and the second, doubled to the 800ms cap, to 800ms. The budget
    // assertion beside the schedule adds this to the attempts' timeouts.
    assert_eq!(
        super::retry::longest_waits(super::ATTEMPTS, super::FIRST_DELAY, super::MAX_DELAY),
        1_200
    );
}

/// A configured policy that could outlast its call budget, or the sync fence,
/// is refused; one that fits is the one calls are tried under.
#[test]
fn a_retry_policy_is_refused_unless_it_fits_its_budget() {
    use std::time::Duration;
    let fits = super::RetryPolicy::new(
        2,
        Duration::from_secs(1),
        super::FIRST_DELAY,
        Duration::from_millis(400),
        Duration::from_secs(5),
        crate::store::SYNC_RUN,
    )
    .expect("two one-second tries and their wait fit five seconds");
    assert_eq!(fits.attempt_timeout(), Duration::from_secs(1));
    assert_eq!(fits.call_budget(), Duration::from_secs(5));
    assert_ne!(fits, super::RetryPolicy::default());
    for (attempts, timeout, budget) in [(3, 4, 10), (0, 1, 10), (3, 1, 40)] {
        assert!(
            super::RetryPolicy::new(
                attempts,
                Duration::from_secs(timeout),
                super::FIRST_DELAY,
                super::MAX_DELAY,
                Duration::from_secs(budget),
                crate::store::SYNC_RUN,
            )
            .is_none(),
            "{attempts} x {timeout}s in {budget}s"
        );
    }
}

/// The two hosts a fire travels between, kept apart.
///
/// `api_base` is where this daemon POSTS a schedule, and `destination` is
/// where the vendor later CALLS BACK. Swapping the two registers every
/// schedule to fire at the scheduler's own API — a loop that looks configured
/// and delivers nothing.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the client is only stored for the accessors to read past, never sent"
)]
async fn the_scheduler_host_and_the_callback_host_are_not_the_same_value() {
    let config = QStash::fixed(
        reqwest::Client::new(),
        af_crypto::secret::SecretString::new("token-fixture".to_owned()),
        "https://daemon.example.test/v1/fires".to_owned(),
        "https://qstash.example.test".to_owned(),
    );
    let credentials = config.credentials().await.expect("fixed credentials read");

    assert_eq!(credentials.api_base, "https://qstash.example.test");
    assert_eq!(config.destination(), "https://daemon.example.test/v1/fires");
    assert_ne!(
        credentials.api_base,
        config.destination(),
        "the host a schedule is registered AT and the host it fires BACK to \
         are opposite ends of the round trip"
    );
}
