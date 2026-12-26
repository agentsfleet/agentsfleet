//! How a conversation's own usage corrects the estimate of its input.

use super::Load;

/// A load whose last call was estimated at `planned` and reported `actual`.
fn taught(planned: u64, actual: u64) -> Load {
    let mut load = Load::new();
    load.plan(planned);
    load.report(actual);
    load.learn();
    load
}

// Value: protects=a dense conversation is summarized before its provider
// refuses it; fails_when=the estimate ignores what the provider reported, or a
// plain conversation is counted below its own estimate; seam=the measure every
// window is planned with.
#[test]
fn the_estimate_follows_what_the_provider_reported_and_never_falls_below_itself() {
    assert_eq!(Load::new().measured(1_000), 1_000, "nothing was learned");
    let dense = taught(1_000, 1_500);
    assert_eq!(dense.measured(1_000), 1_500, "the same request");
    assert_eq!(dense.measured(1_400), 1_900, "what was added, as estimated");
    assert_eq!(dense.measured(500), 750, "what is left, in proportion");
    assert_eq!(dense.measured(333), 500, "rounded up");
    assert_eq!(dense.measured(0), 0);
    let sparse = taught(1_000, 600);
    for estimate in [0, 500, 1_000, 1_400] {
        assert_eq!(sparse.measured(estimate), estimate);
    }
    assert_eq!(taught(100, 0).measured(1_000), 1_000, "no usage reported");
    assert_eq!(taught(1, u64::MAX).measured(u64::MAX), u64::MAX);
    assert_eq!(taught(u64::MAX, u64::MAX).measured(7), 7);
}

// Value: protects=a turn of images leaves the room its text still has;
// fails_when=what the images cost is charged again for every token of text.
#[test]
fn what_images_cost_is_not_charged_again_for_the_text_after_them() {
    let pictured = taught(1_000, 9_000);
    assert_eq!(pictured.measured(41_000), 49_000);
}

#[test]
fn one_report_teaches_once_and_the_next_replaces_it() {
    let mut load = taught(100, 200);
    load.plan(1_000);
    load.learn();
    assert_eq!(load.measured(50), 100, "no new report, nothing new learned");
    load.report(1_100);
    load.learn();
    assert_eq!(load.measured(1_000), 1_100);
}

// Value: a request its provider refused as too long is never measured as
// fitting again, whatever was learned before.
#[test]
fn a_refused_request_measures_at_least_the_window_it_did_not_fit() {
    let mut load = taught(100, 120);
    load.refused(1_000);
    assert_eq!(load.measured(100), 1_000);
    assert_eq!(load.measured(50), 500);

    let mut denser = taught(1_000, 2_000);
    denser.refused(1_500);
    assert_eq!(denser.measured(1_000), 2_000, "a refusal lowers nothing");
}

#[test]
fn a_call_has_shown_text_only_until_the_next_one_starts() {
    let load = Load::new();
    assert!(!load.has_shown());
    load.show();
    assert!(load.has_shown());
    load.started();
    assert!(!load.has_shown());
}
