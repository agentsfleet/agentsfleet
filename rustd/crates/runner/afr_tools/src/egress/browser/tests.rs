#![expect(clippy::unwrap_used, reason = "test fixtures should fail loudly")]

use std::io;
use std::net::{IpAddr, Ipv4Addr};

use af_core::clock::SystemClock;
use af_core::test_util::trace::Capture;
use af_egress::fixture::policy;
use af_egress::testing::{CountingMint, FakeResolver};
use af_wire::policy::{
    HttpEgress, HttpJsonFieldRule, HttpMethod, HttpOriginPolicy, HttpPathMatch, HttpRequestRule,
};

use super::{Egress, Resolve, check_browser_request};

const ORIGIN: &str = "example.org";
const PUBLIC: Ipv4Addr = Ipv4Addr::new(93, 184, 216, 34);

#[derive(Debug)]
struct FixtureResolver;

#[async_trait::async_trait]
impl Resolve for FixtureResolver {
    async fn resolve(&self, host: &str) -> io::Result<Vec<IpAddr>> {
        let address = match host {
            "private.example.org" => Ipv4Addr::new(10, 0, 0, 5),
            "metadata.example.org" => Ipv4Addr::new(169, 254, 169, 254),
            _ => PUBLIC,
        };
        Ok(vec![address.into()])
    }
}

#[tokio::test]
async fn the_browser_refuses_a_private_address() {
    let mut policy = policy();
    policy.network_policy.http_egress = HttpEgress::Public;
    let mint = CountingMint::never();
    let mut guard = Egress::new("run", &policy, &mint, &SystemClock);
    for url in [
        "https://private.example.org/",
        "https://169.254.169.254/",
        "https://metadata.example.org/",
    ] {
        let refused =
            check_browser_request(&mut guard, &FixtureResolver, "GET".into(), url.into(), None)
                .await
                .unwrap_err();
        assert_eq!(refused.code.as_str(), "blocked_address");
    }
    assert_eq!(mint.asked(), 0);
}

#[tokio::test]
async fn the_browser_refuses_a_host_a_private_fleet_lacks() {
    let mut policy = policy();
    policy.network_policy.http_egress = HttpEgress::Restricted;
    policy.network_policy.allow = vec![ORIGIN.into()];
    let mint = CountingMint::never();
    let mut guard = Egress::new("run", &policy, &mint, &SystemClock);
    let refused = check_browser_request(
        &mut guard,
        &FixtureResolver,
        "GET".into(),
        "https://www.booking.com/".into(),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code.as_str(), "host_not_allowed");
    assert!(refused.detail.contains("request_access"));
    let allowed = check_browser_request(
        &mut guard,
        &FixtureResolver,
        "GET".into(),
        "https://example.org/".into(),
        None,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(allowed.name, ORIGIN);
    assert_eq!(allowed.addresses, [PUBLIC]);
    assert_eq!(mint.asked(), 0);
}

#[tokio::test]
async fn a_browser_form_post_is_judged_by_its_method_and_body() {
    let mut policy = policy();
    policy.network_policy.http_egress = HttpEgress::Public;
    policy.http_origin_policies = vec![origin_policy()];
    let mint = CountingMint::never();
    let mut guard = Egress::new("run", &policy, &mint, &SystemClock);
    for (method, path, body, allowed) in [
        ("GET", "/same", None, true),
        ("POST", "/same", Some("status=fixture"), false),
        ("POST", "/body", Some(r#"{"allowed":true}"#), true),
        ("POST", "/body", Some(r#"{"allowed":false}"#), false),
        ("POST", "/body", None, false),
    ] {
        let answer = check_browser_request(
            &mut guard,
            &FixtureResolver,
            method.into(),
            format!("https://{ORIGIN}{path}"),
            body.map(str::to_owned),
        )
        .await;
        assert_eq!(answer.is_ok(), allowed, "{method} {path} {body:?}");
    }
    assert_eq!(mint.asked(), 0);
}

fn origin_policy() -> HttpOriginPolicy<'static> {
    HttpOriginPolicy {
        host: ORIGIN.into(),
        credential_names: Vec::new(),
        requests: vec![
            HttpRequestRule {
                method: HttpMethod::Get,
                path: "/same".into(),
                path_match: HttpPathMatch::Exact,
                json_fields: Vec::new(),
                permitted_fields: None,
            },
            HttpRequestRule {
                method: HttpMethod::Post,
                path: "/body".into(),
                path_match: HttpPathMatch::Exact,
                json_fields: vec![HttpJsonFieldRule {
                    name: "allowed".into(),
                    string_value: None,
                    boolean_value: Some(true),
                }],
                permitted_fields: Some(Vec::new()),
            },
        ],
    }
}

#[tokio::test]
async fn a_browser_host_needs_a_resolved_address_the_guest_can_bind() {
    let capture = Capture::install();
    let mut policy = policy();
    policy.network_policy.http_egress = HttpEgress::Public;
    let mint = CountingMint::never();
    let mut guard = Egress::new("run", &policy, &mint, &SystemClock);
    let ipv6: IpAddr = "2606:4700:4700::1111".parse().unwrap();
    let resolver = FakeResolver::answering(&[(ORIGIN, &[ipv6])]);
    for host in [ORIGIN, "missing.example.org"] {
        let refused = check_browser_request(
            &mut guard,
            &resolver,
            "GET".into(),
            format!("https://{host}/"),
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(refused.code.as_str(), "upstream_unreachable");
        assert_eq!(
            refused.detail,
            "The browser destination has no reachable IPv4 address."
        );
    }
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("error_kind") == Some("NotFound"))
    );
    assert_eq!(mint.asked(), 0);
}
