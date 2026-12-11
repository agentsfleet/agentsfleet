//! What a fleet's toggles and approved grants become on the wire.

use std::borrow::Cow;

use af_fleet_runtime::config::{HttpEgress as Stored, RepositoryBinding as Approved};
use af_wire::policy::{HttpEgress, RepositoryAccess};

use super::{Network, network, wire_binding};

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn allow<'a>(policy: &'a af_wire::policy::NetworkPolicy<'_>) -> Vec<&'a str> {
    policy.allow.iter().map(Cow::as_ref).collect()
}

#[test]
fn restricted_fleet_blocks_all_public_hosts_and_packages() {
    let policy = network(Network::default());

    assert_eq!(allow(&policy), [] as [&str; 0]);
    assert_eq!(policy.http_egress, HttpEgress::Restricted);
    assert!(!policy.package_manager_domains);
}

#[test]
fn packages_posture_keeps_restricted_and_empty_per_host_allow() {
    let policy = network(Network {
        http_egress: Stored::Restricted,
        package_domains: true,
    });

    assert_eq!(policy.http_egress, HttpEgress::Restricted);
    assert!(policy.package_manager_domains);
    assert_eq!(allow(&policy), [] as [&str; 0]);
}

#[test]
fn allow_all_posture_opens_public_egress() {
    let policy = network(Network {
        http_egress: Stored::Public,
        package_domains: false,
    });

    assert_eq!(policy.http_egress, HttpEgress::Public);
    assert!(!policy.package_manager_domains);
    assert_eq!(allow(&policy), [] as [&str; 0]);
}

#[test]
fn an_approved_write_scope_reaches_the_run_unchanged() -> Outcome {
    let approved = Approved::parse(
        r#"{"repositories":["acme/payments","acme/ledger"],"access":"write","base":"main"}"#,
    )?;
    let carried = wire_binding(&approved, Some("agentsfleet-repair/evt-1"));

    assert_eq!(carried.repositories, vec!["acme/payments", "acme/ledger"]);
    assert_eq!(carried.access, RepositoryAccess::Write);
    assert_eq!(carried.base_for("acme/payments"), Some("main"));
    assert_eq!(carried.base_for("acme/ledger"), Some("main"));
    assert_eq!(
        carried.repair_branch.as_deref(),
        Some("agentsfleet-repair/evt-1")
    );
    Ok(())
}

#[test]
fn a_read_scope_names_no_base() -> Outcome {
    let approved = Approved::parse(r#"{"repositories":["acme/widgets"],"access":"read"}"#)?;
    let carried = wire_binding(&approved, None);

    assert_eq!(carried.access, RepositoryAccess::Read);
    assert!(carried.bases.is_empty());
    assert_eq!(carried.base_for("acme/widgets"), None);
    assert_eq!(carried.repair_branch, None);
    Ok(())
}
