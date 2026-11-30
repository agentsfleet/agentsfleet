#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]
//! What a restore ends with: the run's hosts file given to the renewed guest
//! again, and the plan read back in force.

use std::sync::Arc;
use std::sync::PoisonError;

use afr_engine::{Allowlist, Generation};
use std::net::Ipv4Addr;

use super::super::tests::{Guest, serving};
use super::{Reach, Vm};
use crate::engine::parts::Parts;
use crate::engine::prepare_tests::{ID, engine, kept};

/// A restore of a run that reaches an allowlist hands the renewed guest that
/// allowlist's hosts file whole, before the plan reads back in force; a run
/// that reaches nothing gives it none.
#[tokio::test]
async fn a_restore_gives_the_renewed_guest_the_runs_hosts_file_again() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), "/usr/bin/true");
    let allowlist = Allowlist::new(vec![(
        "kept.example".to_owned(),
        Ipv4Addr::new(203, 0, 113, 7),
    )])
    .unwrap();
    let guest = Arc::new(Guest::default());
    let isolated = Arc::new(Guest::default());
    let vm = |plan: Reach, guest: &Arc<Guest>| {
        let mut kept = kept(&engine, ID);
        kept.plan.reach = plan;
        kept.plan.generation = Generation(4);
        Vm::new(
            Arc::clone(&engine.shared),
            kept,
            serving(root.path(), guest),
            Parts::default(),
        )
    };

    vm(Reach::Allowed(allowlist.clone()), &guest)
        .in_force_again()
        .await
        .unwrap();
    vm(Reach::Isolated, &isolated)
        .in_force_again()
        .await
        .unwrap();

    let told = guest
        .hosts
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let none = isolated
        .hosts
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(told, allowlist.hosts_file());
    assert_eq!(none, "");
}
