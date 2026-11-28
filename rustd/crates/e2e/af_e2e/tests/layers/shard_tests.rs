//! Every crate runs in exactly one unit shard and one coverage shard.

use std::collections::BTreeSet;

use crate::shards;
use crate::workspace::{Workspace, planted};

#[test]
fn every_crate_runs_in_exactly_one_unit_shard() {
    let workspace = Workspace::load();
    let unit = shards::make_file("test-unit.mk");
    let declared = shards::declared(&unit, "RUSTD_UNIT_");
    let names: Vec<&str> = declared.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["daemon", "daemon-libs", "runner"],
        "the unit shards CI runs by target name"
    );
    for name in &names {
        assert!(
            unit.contains(&format!("test-unit-rustd-{name}:")),
            "no target for shard {name}"
        );
    }
    let violations = shards::coverage(&workspace, &declared, &shards::Shards::new());
    assert!(violations.is_empty(), "unit shards: {violations:#?}");

    let integration = shards::make_file("test-integration-rustd.mk");
    let measured = shards::declared(&integration, "RUSTD_COVER_");
    let listed: BTreeSet<String> = shards::words(&integration, "RUSTD_SHARDS")
        .into_iter()
        .collect();
    assert_eq!(
        listed,
        shards::runs(&integration, "RUSTD_COVER_", &measured),
        "RUSTD_SHARDS lists every coverage shard, or the parts it is split into"
    );
    let handed = shards::handed_over(&integration, "RUSTD_COVER_");
    let violations = shards::coverage(&workspace, &measured, &handed);
    assert!(violations.is_empty(), "coverage shards: {violations:#?}");
}

#[test]
fn a_crate_in_two_shards_or_none_is_named() {
    let workspace = planted(&[
        ("crates/daemon/afd_x", "afd_x", ""),
        ("crates/daemon/main", "agentsfleetd", ""),
        ("crates/runner/afr_y", "afr_y", ""),
    ]);
    let text = "RUSTD_UNIT_ONE_DIRS := crates/daemon/*\nRUSTD_UNIT_TWO_DIRS := crates/daemon/main crates/runner/afr_y\n";
    assert_eq!(
        shards::coverage(
            &workspace,
            &shards::declared(text, "RUSTD_UNIT_"),
            &shards::Shards::new()
        ),
        [
            "agentsfleetd (crates/daemon/main) is in shards [\"one\", \"two\"]",
            "shard two names crates/runner/afr_y, not a layer group",
        ]
    );
    let none = shards::declared("RUSTD_UNIT_ONE_DIRS := crates/runner/*\n", "RUSTD_UNIT_");
    let violations = shards::coverage(&workspace, &none, &shards::Shards::new());
    assert_eq!(violations.len(), 2, "{violations:#?}");
}

#[test]
fn a_shard_hands_a_folder_to_another_only_by_naming_it() {
    let workspace = planted(&[
        ("crates/daemon/afd_x", "afd_x", ""),
        ("crates/daemon/afd_z", "afd_z", ""),
    ]);
    let text = "RUSTD_COVER_REST_DIRS := crates/daemon/*\nRUSTD_COVER_REST_EXCEPT := crates/daemon/afd_x*\nRUSTD_COVER_API_DIRS := crates/daemon/afd_x*\n";
    let handed = shards::handed_over(text, "RUSTD_COVER_");
    let declared = shards::declared(text, "RUSTD_COVER_");
    let violations = shards::coverage(&workspace, &declared, &handed);
    assert!(violations.is_empty(), "{violations:#?}");
    assert_eq!(
        shards::coverage(&workspace, &declared, &shards::Shards::new()),
        ["afd_x (crates/daemon/afd_x) is in shards [\"api\", \"rest\"]"]
    );
}
