#![expect(clippy::expect_used, reason = "test preconditions must fail loudly")]

use reqwest::Url;
use reqwest::header::{HeaderMap, HeaderValue, LOCATION};

use super::{Chain, Stop, Target, follows};
use crate::SignInChoice;
use crate::testing::{inbound, redirected};

/// Redirects every chain here follows.
const HOPS: crate::Limits = crate::Limits {
    max_redirects: 3,
    ..crate::Limits::DEFAULT
};

const FIRST: &str = "https://api.github.com/start";

#[test]
fn the_twenty_first_redirect_is_refused() {
    let first = Url::parse(FIRST).expect("fixture URL");
    let mut chain = Chain::new(
        &first,
        Vec::new(),
        SignInChoice::Automatic,
        crate::Limits::DEFAULT,
    );
    let mut current = first;
    for index in 1..=20 {
        let mut reply = redirected(302, &current, &format!("/hop/{index}"));
        let draft = chain
            .next(&mut reply)
            .expect("bounded hop")
            .expect("continuation");
        current = Url::parse(&draft.url).expect("draft URL");
    }
    let mut final_reply = inbound(200, "actual job error");
    assert!(chain.next(&mut final_reply).expect("final body").is_none());
    assert_eq!(final_reply.followed_redirects, 20);
    let mut next = redirected(302, &current, "/hop/21");
    assert!(matches!(chain.next(&mut next), Err(Stop::HopLimit)));
}

#[test]
fn a_chosen_redirect_count_stops_the_chain_sooner() {
    let first = Url::parse(FIRST).expect("fixture URL");
    let mut chain = Chain::new(
        &first,
        Vec::new(),
        SignInChoice::Automatic,
        crate::Limits {
            max_redirects: 1,
            ..crate::Limits::DEFAULT
        },
    );
    assert_eq!(chain.host(), "api.github.com");
    let mut reply = redirected(302, &first, "/hop/1");
    let draft = chain
        .next(&mut reply)
        .expect("bounded hop")
        .expect("continuation");
    let current = Url::parse(&draft.url).expect("draft URL");
    let mut second = redirected(302, &current, "/hop/2");
    assert!(matches!(chain.next(&mut second), Err(Stop::HopLimit)));
}

#[test]
fn should_refuse_repeated_normalized_targets_before_the_hop_limit() {
    let first = Url::parse("https://API.GITHUB.COM:443/start#initial").expect("fixture URL");
    let mut chain = Chain::new(&first, Vec::new(), SignInChoice::Automatic, HOPS);
    let mut fragment = redirected(301, &first, "/start#changed");
    assert!(matches!(chain.next(&mut fragment), Err(Stop::Loop)));
    for index in 1..=3 {
        let mut next = redirected(307, &first, &format!("/different/{index}"));
        assert!(chain.next(&mut next).expect("new target").is_some());
    }
    let mut repeated = redirected(308, &first, FIRST);
    assert!(matches!(chain.next(&mut repeated), Err(Stop::Loop)));
}

#[test]
fn should_refuse_invalid_or_ambiguous_locations() {
    let base = Url::parse(FIRST).expect("fixture URL");
    for raw in [String::new(), "../".repeat(2731), "https://[".to_owned()] {
        assert_eq!(
            Target::new(&base, &raw).expect_err("invalid Location"),
            Stop::InvalidTarget
        );
    }
    let prefix = "https://storage.example/";
    let long_base =
        Url::parse(&format!("{prefix}{}", "x".repeat(8190 - prefix.len()))).expect("long base");
    assert_eq!(
        Target::new(&long_base, "?q=overflow").expect_err("resolved URL exceeds the bound"),
        Stop::InvalidTarget
    );
    let mut headers = HeaderMap::new();
    assert!(Target::from_headers(&base, &headers).is_none());
    headers.append(LOCATION, HeaderValue::from_static("/one"));
    headers.append(LOCATION, HeaderValue::from_static("/two"));
    assert!(Target::from_headers(&base, &headers).is_none());
    let mut chain = Chain::new(&base, Vec::new(), SignInChoice::Automatic, HOPS);
    assert!(matches!(
        chain.next(&mut inbound(302, "")),
        Err(Stop::InvalidTarget)
    ));
}

#[test]
fn should_emit_one_terminal_outcome_at_its_severity() {
    let capture = af_core::test_util::trace::Capture::install();
    let first = Url::parse(FIRST).expect("URL");
    for status in [200, 403] {
        let mut chain = Chain::new(&first, Vec::new(), SignInChoice::Automatic, HOPS);
        chain
            .next(&mut redirected(302, &first, "/download"))
            .expect("hop");
        chain.next(&mut inbound(status, "source")).expect("body");
        chain.finish();
    }
    let completed = capture.only("http_redirect_completed");
    assert_eq!(completed.level, tracing::Level::INFO);
    assert_eq!(completed.field("status"), Some("200"));
    let failed = capture.only("http_redirect_failed");
    assert_eq!(failed.level, tracing::Level::WARN);
    assert_eq!(failed.field("status"), Some("403"));
    assert_eq!(failed.field("hop_count"), Some("1"));
    assert_eq!(
        failed.field("error_code"),
        Some(af_core::error_code::INTERNAL_OPERATION_FAILED.as_str())
    );
}

#[test]
fn should_drop_modeled_headers_and_sign_in_permanently_after_an_origin_change() {
    let base = Url::parse(FIRST).expect("fixture URL");
    let mut chain = Chain::new(
        &base,
        vec![("X-Custom".into(), "original".into())],
        SignInChoice::Automatic,
        HOPS,
    );
    let mut relative = redirected(301, &base, "/same-origin");
    let same = chain.next(&mut relative).expect("hop").expect("draft");
    assert_eq!(same.headers.len(), 1);
    assert_eq!(same.sign_in, SignInChoice::Automatic);

    let mut port = redirected(302, &base, "https://api.github.com:8443/other-port");
    let cross = chain.next(&mut port).expect("hop").expect("draft");
    assert_eq!(cross.headers, Vec::new());
    assert_eq!(cross.sign_in, SignInChoice::Never);

    let mut back = redirected(303, &base, "/returned");
    let returned = chain.next(&mut back).expect("hop").expect("draft");
    assert_eq!(returned.headers, Vec::new());
    assert_eq!(returned.sign_in, SignInChoice::Never);

    for status in [301, 302, 303, 307, 308] {
        assert!(follows(status));
    }
    for status in [200, 300, 304, 305, 400, 500] {
        assert!(!follows(status));
    }
}

#[test]
fn redirect_from_untrusted_host_to_signed_in_host_never_gains_sign_in() {
    let evil = Url::parse("https://evil.example/bounce").expect("evil URL");
    let mut chain = Chain::new(&evil, Vec::new(), SignInChoice::Automatic, HOPS);
    let mut bounce = redirected(302, &evil, "https://demo-grafana.internal/api/admin");
    let next = chain.next(&mut bounce).expect("hop").expect("draft");
    assert_eq!(next.url, "https://demo-grafana.internal/api/admin");
    assert_eq!(next.sign_in, SignInChoice::Never);
}
