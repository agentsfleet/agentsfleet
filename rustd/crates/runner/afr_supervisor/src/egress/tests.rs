//! The run's egress: which hosts are merged, how each policy maps to a
//! network, and why a host that cannot be admitted refuses the run.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use af_core::error_code::INTERNAL_OPERATION_FAILED;
use af_wire::policy::{HttpEgress, PACKAGE_MANAGER_DOMAINS};
use af_wire::runner::NetworkPolicy;
use afr_engine::{Allowlist, Network};

use super::{Bound, Egress, Named};
use crate::test_support::{FakeResolver, assigned};

/// Registry hosts.
const A: &str = "a.example";
const B: &str = "b.example";
const C: &str = "c.example";
/// A host the resolver answers with IPv6 alone.
const V6_ONLY: &str = "v6.example";
/// A host the resolver has never heard of.
const UNKNOWN: &str = "unknown.example";
/// The address every named host answers with, and a second one.
const FIRST: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
const SECOND: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 2);
/// Hosts the resolver answers with an address no fleet may reach.
const METADATA: &str = "metadata.example";
const LAN: &str = "lan.example";
const TAILNET: &str = "tailnet.example";
const LOOPBACK: &str = "loopback.example";
const MAPPED: &str = "mapped.example";
const MIXED: &str = "mixed.example";
const METADATA_ADDRESS: Ipv4Addr = Ipv4Addr::new(169, 254, 169, 254);
const LAN_ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 1, 2, 3);
const TAILNET_ADDRESS: Ipv4Addr = Ipv4Addr::new(100, 101, 102, 103);

#[test]
fn only_the_public_assignment_and_public_fleet_have_a_browser() {
    for (bound, public) in [
        (Bound::Host, true),
        (Bound::Isolated, false),
        (Bound::Allowed(Allowlist::default()), false),
    ] {
        assert_eq!(bound.permits_browser(HttpEgress::Public), public);
        assert!(!bound.permits_browser(HttpEgress::Restricted));
    }
}

fn allow_list(registry: &[&'static str]) -> Egress {
    assigned(NetworkPolicy::AllowListEgress, registry)
}

fn resolver() -> FakeResolver {
    let v4 = [IpAddr::V4(FIRST)];
    FakeResolver::answering(&[
        (A, &v4),
        (B, &[IpAddr::V4(SECOND), IpAddr::V6(Ipv6Addr::LOCALHOST)]),
        (C, &v4),
        (V6_ONLY, &[IpAddr::V6(Ipv6Addr::LOCALHOST)]),
    ])
}

/// The answers each blocked host resolves to, and one public host.
fn blocking_resolver() -> FakeResolver {
    FakeResolver::answering(&[
        (METADATA, &[IpAddr::V4(METADATA_ADDRESS)]),
        (LAN, &[IpAddr::V4(LAN_ADDRESS)]),
        (TAILNET, &[IpAddr::V4(TAILNET_ADDRESS)]),
        (LOOPBACK, &[IpAddr::V4(Ipv4Addr::LOCALHOST)]),
        (MAPPED, &[IpAddr::V6(METADATA_ADDRESS.to_ipv6_mapped())]),
        (MIXED, &[IpAddr::V4(FIRST), IpAddr::V4(LAN_ADDRESS)]),
        (A, &[IpAddr::V4(FIRST)]),
    ])
}

/// Each host's name, dropping who named it.
fn names(hosts: &[(String, Named)]) -> Vec<&str> {
    hosts.iter().map(|(host, _named)| host.as_str()).collect()
}

/// Operator registry hosts come through once in order; an empty registry list
/// uses the runner's curated package domains.
#[test]
fn test_egress_plan_lists_registry_or_package_domains() {
    let egress = allow_list(&[A, B, A]);

    assert_eq!(
        egress.hosts(),
        [(A, Named::Registry), (B, Named::Registry)].map(|(host, named)| (host.to_owned(), named))
    );
    assert_eq!(
        names(&allow_list(&[]).hosts()),
        PACKAGE_MANAGER_DOMAINS,
        "an operator who named no registry gets the runner's own"
    );
}

/// An entry may carry a port, a scheme or a path, and either case; the
/// kernel set admits addresses, so only the host is kept, and two spellings
/// of one host are one host. An entry no host can be read from stays as
/// written, for the resolver to refuse by name.
#[test]
fn an_entry_keeps_its_host_and_drops_its_port_scheme_and_path() {
    let egress = allow_list(&[
        "a.example:443",
        "A.Example:8443",
        B,
        "https://c.example/v1",
        "c.example:443",
        "[::1]:80",
        "a b",
    ]);

    assert_eq!(names(&egress.hosts()), [A, B, C, "::1", "a b"]);
}

/// Each posture maps to its network: the host's, none, or the resolved
/// allowlist, whose addresses are only the IPv4 ones.
#[tokio::test]
async fn each_policy_binds_to_its_network() {
    let resolver = resolver();
    let bind = |egress: Egress| {
        let resolver = &resolver;
        async move { egress.bind(resolver).await.unwrap() }
    };

    let open = bind(assigned(NetworkPolicy::AllowAll, &[A])).await;
    let shut = bind(assigned(NetworkPolicy::DenyAllEgress, &[A])).await;
    let listed = bind(allow_list(&[A, B])).await;

    assert_eq!(open, Bound::Host);
    assert_eq!(shut, Bound::Isolated);
    let expected = Allowlist::new(vec![(A.to_owned(), FIRST), (B.to_owned(), SECOND)]).unwrap();
    assert_eq!(listed, Bound::Allowed(expected));
    assert_eq!(open.network(), Network::Host);
    assert_eq!(shut.network(), Network::Isolated);
    assert!(matches!(listed.network(), Network::Allowed(_)));
}

/// A runner with no readable assignment reaches nothing.
#[tokio::test]
async fn a_closed_egress_reaches_nothing() {
    let bound = Egress::closed().bind(&resolver()).await.unwrap();

    assert_eq!(bound, Bound::Isolated);
}

/// An unknown host and a host with no IPv4 address each refuse with a reason
/// naming the host; each is logged under the internal code a runner failure
/// is read by.
#[tokio::test]
async fn test_egress_setup_failures_refuse_the_run() {
    let resolver = resolver();
    let refused = |host: &'static str| {
        let resolver = &resolver;
        async move { allow_list(&[host]).bind(resolver).await.unwrap_err() }
    };

    let unknown = refused(UNKNOWN).await;
    let v6_only = refused(V6_ONLY).await;

    let expected = [
        (
            &unknown,
            format!("egress host {UNKNOWN} could not be resolved"),
        ),
        (
            &v6_only,
            format!("egress host {V6_ONLY} resolves to no IPv4 address"),
        ),
    ];
    for (failure, reason) in expected {
        assert!(failure.to_string().contains(&reason), "{failure}");
        assert_eq!(failure.code(), INTERNAL_OPERATION_FAILED, "{failure}");
        assert!(!failure.is_egress_blocked(), "{failure}");
    }
}

/// A default public host is refused when any address it resolves to is private
/// or reserved; an operator's explicit registry mirror on a private range is admitted.
#[tokio::test]
async fn test_a_registry_host_at_a_private_address_is_admitted() {
    let bound = allow_list(&[LAN, A])
        .bind(&blocking_resolver())
        .await
        .unwrap();

    let expected =
        Allowlist::new(vec![(LAN.to_owned(), LAN_ADDRESS), (A.to_owned(), FIRST)]).unwrap();
    assert_eq!(bound, Bound::Allowed(expected));
}

#[tokio::test]
async fn test_default_package_domain_at_a_blocked_address_refuses_the_run() {
    let blocked_pkg = PACKAGE_MANAGER_DOMAINS[0];
    let resolver = FakeResolver::answering(&[(blocked_pkg, &[IpAddr::V4(LAN_ADDRESS)])]);
    let failure = allow_list(&[]).bind(&resolver).await.unwrap_err();
    assert!(failure.is_egress_blocked(), "{failure}");
    let reason = failure.to_string();
    assert!(reason.contains(blocked_pkg), "{reason}");
    assert!(
        !reason.contains(&LAN_ADDRESS.to_string()),
        "no address is named: {reason}"
    );
    assert_eq!(failure.code(), INTERNAL_OPERATION_FAILED, "{failure}");
}

/// Every plan this process gives out is numbered above the one before, so a
/// parked sandbox's next plan is never mistaken for an older one.
#[test]
fn test_each_plan_is_numbered_above_the_last() {
    let first = Bound::Isolated.plan().generation;
    let second = Bound::Host.plan().generation;

    assert!(second > first, "{second:?} after {first:?}");
}
