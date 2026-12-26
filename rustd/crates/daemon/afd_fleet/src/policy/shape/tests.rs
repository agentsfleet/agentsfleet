//! What a fleet's toggles and checkout repositories become on the wire.

use af_fleet_runtime::config::{Access, HttpEgress as Stored, RepositoryBinding};
use af_wire::policy::{HttpEgress, RepositoryAccess};

use super::{Network, network, wire_binding};

type Outcome = Result<(), Box<dyn std::error::Error>>;

#[test]
fn restricted_fleet_blocks_all_public_hosts_and_packages() {
    let policy = network(Network {
        http_egress: Stored::Restricted,
        package_domains: false,
    });

    assert_eq!(policy.http_egress, HttpEgress::Restricted);
    assert!(!policy.package_manager_domains);
}

#[test]
fn packages_posture_keeps_restricted_and_enables_packages() {
    let policy = network(Network {
        http_egress: Stored::Restricted,
        package_domains: true,
    });

    assert_eq!(policy.http_egress, HttpEgress::Restricted);
    assert!(policy.package_manager_domains);
}

#[test]
fn allow_all_posture_opens_public_egress() {
    let policy = network(Network::default());

    assert_eq!(policy.http_egress, HttpEgress::Public);
    assert!(!policy.package_manager_domains);
}

#[test]
fn a_write_checkout_binding_reaches_the_run_unchanged() -> Outcome {
    let binding = RepositoryBinding::from_configured_with_origins(
        [
            (
                "github".to_owned(),
                "acme/payments".to_owned(),
                Some("main".to_owned()),
                None,
            ),
            (
                "gitlab".to_owned(),
                "acme/ledger".to_owned(),
                Some("main".to_owned()),
                Some("https://git.acme.internal/".to_owned()),
            ),
        ],
        Access::Write,
    )
    .ok_or("configured binding")?;
    let carried = wire_binding(&binding, Some("agentsfleet-repair/evt-1"));

    assert_eq!(carried.repositories, vec!["acme/payments", "acme/ledger"]);
    assert_eq!(carried.access, RepositoryAccess::Write);
    assert_eq!(carried.base_for("acme/payments"), Some("main"));
    assert_eq!(carried.base_for("acme/ledger"), Some("main"));
    assert_eq!(carried.provider_for("acme/payments"), "github");
    assert_eq!(carried.provider_for("acme/ledger"), "gitlab");
    assert_eq!(carried.origin_for("acme/payments"), None);
    assert_eq!(
        carried.origin_for("acme/ledger"),
        Some("https://git.acme.internal/")
    );
    assert_eq!(
        carried.repair_branch.as_deref(),
        Some("agentsfleet-repair/evt-1")
    );
    Ok(())
}

#[test]
fn a_read_checkout_binding_names_no_base() -> Outcome {
    let binding = RepositoryBinding::from_configured_with_origins(
        [("github".to_owned(), "acme/widgets".to_owned(), None, None)],
        Access::Read,
    )
    .ok_or("configured binding")?;
    let carried = wire_binding(&binding, None);

    assert_eq!(carried.access, RepositoryAccess::Read);
    assert!(carried.bases.is_empty());
    assert_eq!(carried.base_for("acme/widgets"), None);
    assert_eq!(carried.repair_branch, None);
    Ok(())
}
