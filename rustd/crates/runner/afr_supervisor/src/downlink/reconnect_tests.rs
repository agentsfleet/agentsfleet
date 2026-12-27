use super::{HTTP3_SKIP, Outcome, Preference, Recovery};
use af_stream::Reason;
use std::{collections::HashSet, time::Duration};
use tokio::time::Instant;

type Proof<T = ()> = crate::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[test]
fn unanswered_sessions_keep_backoff_until_an_answered_session_resets_it() -> crate::Result<()> {
    let mut recovery = Recovery::new(crate::client::backoff().with_jitter_seed(7));
    let first = recovery.after(false)?;
    assert!((Duration::from_millis(250)..Duration::from_millis(500)).contains(&first));
    let second = recovery.after(false)?;
    assert!((Duration::from_millis(500)..Duration::from_secs(1)).contains(&second));
    let third = recovery.after(false)?;
    assert!((Duration::from_secs(1)..Duration::from_secs(2)).contains(&third));
    assert_eq!(recovery.after(true)?, first);
    Ok(())
}

#[test]
fn reconnects_spread_over_the_jitter_window_and_never_exceed_the_cap() -> crate::Result<()> {
    let mut buckets = HashSet::new();
    for seed in 0..100 {
        let mut recovery = Recovery::new(crate::client::backoff().with_jitter_seed(seed));
        let first = recovery.after(false)?;
        assert!(first <= Duration::from_secs(2));
        buckets.insert(first.as_millis() / 50);
        for _ in 0..20 {
            assert!(recovery.after(false)? <= Duration::from_secs(30));
        }
    }
    assert!(
        buckets.len() >= 3,
        "100 reconnects must occupy several deterministic time buckets"
    );
    Ok(())
}

#[test]
fn http3_failing_while_http2_connects_skips_http3_for_exactly_the_window() {
    let start = Instant::now();
    let mut preference = Preference::default();
    preference.record(
        Outcome::Carried {
            http3_failure: Some(Reason::Timeout),
        },
        start,
    );
    assert!(preference.skips_http3(start));
    assert!(preference.skips_http3(start + HTTP3_SKIP - Duration::from_millis(1)));
    assert!(!preference.skips_http3(start + HTTP3_SKIP));
}

#[test]
fn a_connect_over_http3_never_skips_http3() {
    let start = Instant::now();
    let mut preference = Preference::default();
    preference.record(
        Outcome::Carried {
            http3_failure: None,
        },
        start,
    );
    assert!(!preference.skips_http3(start));
}

#[test]
fn neither_carrier_connecting_leaves_http3_available_to_the_next_attempt() {
    let start = Instant::now();
    let mut preference = Preference::default();
    preference.record(Outcome::Failed, start);
    assert!(
        !preference.skips_http3(start),
        "a failed attempt sent the next one straight to HTTP/2"
    );
}

/// A reopening after an unconfirmed proposal still names the session it
/// resumes, never the proposal the daemon did not confirm.
#[test]
fn an_unconfirmed_proposal_resumes_the_session_before_it() -> Proof {
    let before = af_core::id::Uuid7::parse("019f0000-0000-7000-8000-0000000000b1")?;
    let proposed = af_core::id::Uuid7::parse("019f0000-0000-7000-8000-0000000000b2")?;
    let resuming = super::Resume::Confirming {
        previous: Some(before.clone()),
        proposed: proposed.clone(),
    };
    let fresh = super::Resume::Confirming {
        previous: None,
        proposed: proposed.clone(),
    };

    assert_eq!(resuming.previous(), Some(&before));
    assert_eq!(resuming.unconfirmed(), Some(&proposed));
    assert_eq!(fresh.previous(), None);
    assert_eq!(
        super::Resume::Confirmed(proposed.clone()).previous(),
        Some(&proposed)
    );
    Ok(())
}
