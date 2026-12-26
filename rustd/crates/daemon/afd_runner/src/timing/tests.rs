//! Checked timing retains safety relationships when deployment defaults change.

use std::time::Duration;

use super::{
    HEARTBEAT_INTERVAL, MIN_RUN_SECONDS, RUN_TTL, RUNNER_OFFLINE_AFTER, RunClock, RunSettings,
    SANDBOX_PARK_IDLE, UNCORDON_AFTER,
};

type Checked = Result<(), Box<dyn std::error::Error>>;

#[test]
fn default_and_validated_clocks_share_all_default_durations() -> Checked {
    let settings = garde::Unvalidated::new(RunSettings::default()).validate()?;
    for clock in [
        RunClock::DEFAULT,
        RunClock::default(),
        RunClock::new(&settings),
    ] {
        assert_eq!(clock.ttl(), RUN_TTL);
        assert_eq!(clock.heartbeat_interval(), HEARTBEAT_INTERVAL);
        assert_eq!(clock.offline_after(), RUNNER_OFFLINE_AFTER);
        assert_eq!(clock.uncordon_after(), UNCORDON_AFTER);
        assert_eq!(clock.sandbox_idle_park(), SANDBOX_PARK_IDLE);
    }
    Ok(())
}

#[test]
fn omitted_offline_threshold_follows_ttl_and_an_explicit_threshold_wins() -> Checked {
    let mut settings = RunSettings {
        ttl_seconds: 50,
        ..RunSettings::default()
    };
    let derived = garde::Unvalidated::new(settings).validate()?;
    assert_eq!(
        RunClock::new(&derived).offline_after(),
        Duration::from_secs(150)
    );
    settings.offline_after_seconds = Some(90);
    let explicit = garde::Unvalidated::new(settings).validate()?;
    assert_eq!(
        RunClock::new(&explicit).offline_after(),
        Duration::from_secs(90)
    );
    Ok(())
}

/// A deployment may hold a run, a silent runner and a parked sandbox for as
/// long as it says: two hours, a day and a week here.
#[test]
fn long_times_are_a_deployments_to_choose() -> Checked {
    let settings = RunSettings {
        ttl_seconds: 7_200,
        offline_after_seconds: Some(86_400),
        sandbox_idle_park_seconds: 604_800,
        ..RunSettings::default()
    };
    let clock = RunClock::new(&garde::Unvalidated::new(settings).validate()?);
    assert_eq!(clock.ttl(), Duration::from_hours(2));
    assert_eq!(clock.offline_after(), Duration::from_hours(24));
    Ok(())
}

#[test]
fn each_invalid_safety_relationship_is_rejected() -> Checked {
    let changes: [fn(&mut RunSettings); 7] = [
        |s| s.ttl_seconds = MIN_RUN_SECONDS - 1,
        |s| s.heartbeat_interval_seconds = 0,
        |s| s.heartbeat_interval_seconds = 53,
        |s| s.offline_after_seconds = Some(s.ttl_seconds - 1),
        |s| s.healthy_before_uncordon_seconds = s.heartbeat_interval_seconds,
        |s| s.healthy_before_uncordon_seconds = RUNNER_OFFLINE_AFTER.as_secs(),
        |s| s.sandbox_idle_park_seconds = 0,
    ];
    for change in changes {
        let mut settings = RunSettings::default();
        change(&mut settings);
        let failure = garde::Unvalidated::new(settings)
            .validate()
            .err()
            .ok_or("unsafe timing must refuse validation")?;
        assert_ne!(failure.to_string(), "");
    }
    Ok(())
}
