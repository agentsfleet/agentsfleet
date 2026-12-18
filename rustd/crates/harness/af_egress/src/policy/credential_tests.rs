//! Sign-in attachment rules: static secrets and connected apps sign in only to
//! their bound hosts, caller headers cannot override a sign-in header, and
//! `SignInChoice::Never` attaches nothing.

use super::EgressPolicy;
use super::tests::{draft, refused};
use crate::error::raise;
use crate::fixture::{ELASTIC, GITHUB, GRAFANA, policy, shown};
use crate::sign_in::SignInChoice;

#[test]
fn should_choose_static_and_mintable_sign_ins_only_on_their_bound_hosts() {
    let policy = policy();
    let guard = EgressPolicy::new(&policy);

    let grafana = guard
        .allow(draft("GET", &format!("https://{GRAFANA}/api/search"), &[], None))
        .expect("grafana allowed");
    assert_eq!(grafana.sign_in.as_ref().map(|s| s.name()), Some("grafana"));

    let github = guard
        .allow(draft("GET", &format!("https://{GITHUB}/user"), &[], None))
        .expect("github allowed");
    assert_eq!(github.sign_in.as_ref().map(|s| s.name()), Some("github"));

    let elastic = guard
        .allow(draft("GET", &format!("https://{ELASTIC}/_search"), &[], None))
        .expect("elastic allowed");
    assert_eq!(elastic.sign_in.as_ref().map(|s| s.name()), Some("elastic"));

    let foreign = guard
        .allow(draft("GET", "https://attacker.example/steal", &[], None))
        .expect("public host allowed without sign-in");
    assert!(foreign.sign_in.is_none());
}

#[test]
fn should_refuse_request_header_a_sign_in_sets() {
    let capture = af_core::test_util::trace::Capture::install();
    let conflict = refused(draft(
        "GET",
        &format!("https://{GRAFANA}/api/search"),
        &[("Authorization", "Bearer attacker-token")],
        None,
    ));
    assert_eq!(
        conflict,
        Some(shown(&raise::sign_in_conflict(
            "Authorization",
            GRAFANA,
            "grafana"
        )))
    );
    let event = capture.only("sign_in_refused");
    assert_eq!(event.field("host"), Some(GRAFANA));
    assert_eq!(event.field("reason"), Some("conflict"));
    assert_eq!(event.field("sign_in"), Some("grafana"));

    let custom_conflict = refused(draft(
        "GET",
        &format!("https://{ELASTIC}/_search"),
        &[("x-api-key", "override")],
        None,
    ));
    assert_eq!(
        custom_conflict,
        Some(shown(&raise::sign_in_conflict(
            "x-api-key",
            ELASTIC,
            "elastic"
        )))
    );
}

#[test]
fn should_attach_nothing_when_choice_is_never() {
    let policy = policy();
    let guard = EgressPolicy::new(&policy);

    let mut req = draft(
        "GET",
        &format!("https://{GRAFANA}/api/search"),
        &[("Authorization", "Bearer explicit-ok")],
        None,
    );
    req.sign_in = SignInChoice::Never;
    let allowed = guard.allow(req).expect("Never skips sign-in lookup");
    assert!(allowed.sign_in.is_none());
}

#[test]
fn empty_allowed_hosts_attaches_no_minted_sign_in() {
    let mut policy = policy();
    for mintable in &mut policy.mintable {
        mintable.allowed_hosts.clear();
    }
    let allowed = EgressPolicy::new(&policy)
        .allow(draft("GET", &format!("https://{GITHUB}/user"), &[], None))
        .expect("host allowed without sign-in");
    assert!(allowed.sign_in.is_none());
}
