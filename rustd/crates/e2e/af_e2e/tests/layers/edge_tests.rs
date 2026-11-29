//! Layer edges, dev-dependency cycles and the folder and prefix each crate's
//! layer names.

use crate::rules::{dev_cycles, folders, layer_edges};
use crate::workspace::{Workspace, planted};

#[test]
fn every_crate_depends_on_its_own_layer_or_lower() {
    let violations = layer_edges(&Workspace::load());
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn a_daemon_crate_naming_a_runner_crate_is_refused() {
    let workspace = planted(&[
        (
            "crates/daemon/afd_x",
            "afd_x",
            "[dev-dependencies]\nafr_y.workspace = true\n",
        ),
        ("crates/runner/afr_y", "afr_y", ""),
    ]);
    assert_eq!(
        layer_edges(&workspace),
        [
            "afd_x (crates/daemon/afd_x) Dev → afr_y (crates/runner/afr_y): runner/ and daemon/ never depend on each other"
        ]
    );
}

#[test]
fn an_edge_to_a_higher_layer_or_into_e2e_is_refused() {
    let workspace = planted(&[
        (
            "crates/protocol/af_p",
            "af_p",
            "[build-dependencies]\naf_h.workspace = true\n",
        ),
        (
            "crates/harness/af_h",
            "af_h",
            "[target.'cfg(unix)'.dependencies]\naf_t.workspace = true\n",
        ),
        (
            "crates/e2e/af_t",
            "af_t",
            "[dependencies]\naf_p.workspace = true\n",
        ),
    ]);
    let violations = layer_edges(&workspace);
    assert_eq!(violations.len(), 2, "{violations:#?}");
    assert!(
        violations
            .iter()
            .any(|line| line.starts_with("af_h ") && line.ends_with("nothing depends on e2e/"))
    );
    assert!(violations.iter().any(|line| line.starts_with("af_p ") && line.ends_with("its own layer or a lower one")));
}

#[test]
fn a_guest_crate_names_only_foundation_and_protocol_crates() {
    let workspace = planted(&[
        (
            "crates/guest/afg_x",
            "afg_x",
            "[dependencies]\naf_c.workspace = true\naf_p.workspace = true\nafg_y.workspace = true\nafr_r.workspace = true\n[dev-dependencies]\naf_h.workspace = true\n",
        ),
        ("crates/guest/afg_y", "afg_y", ""),
        ("crates/foundation/af_c", "af_c", ""),
        ("crates/protocol/af_p", "af_p", ""),
        ("crates/harness/af_h", "af_h", ""),
        ("crates/runner/afr_r", "afr_r", ""),
    ]);
    assert_eq!(
        layer_edges(&workspace),
        [
            "afg_x (crates/guest/afg_x) Normal → afr_r (crates/runner/afr_r): guest/ depends only on foundation/ and protocol/",
            "afg_x (crates/guest/afg_x) Dev → af_h (crates/harness/af_h): guest/ depends only on foundation/ and protocol/",
        ]
    );
}

#[test]
fn no_crate_dev_depends_on_a_crate_that_depends_on_it() {
    let cycles = dev_cycles(&Workspace::load());
    assert!(cycles.is_empty(), "{cycles:#?}");
}

#[test]
fn a_planted_dev_cycle_is_named() {
    let workspace = planted(&[
        (
            "crates/daemon/afd_a",
            "afd_a",
            "[dev-dependencies]\nafd_b.workspace = true\n",
        ),
        (
            "crates/daemon/afd_b",
            "afd_b",
            "[dependencies]\nafd_c.workspace = true\n",
        ),
        (
            "crates/daemon/afd_c",
            "afd_c",
            "[dependencies]\nafd_a.workspace = true\n",
        ),
    ]);
    assert_eq!(dev_cycles(&workspace), ["afd_a → afd_b → afd_c → afd_a"]);
}

#[test]
fn every_crate_folder_names_its_crate_and_its_prefix_matches_its_layer() {
    let violations = folders(&Workspace::load());
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn a_crate_in_the_wrong_folder_is_named() {
    let workspace = planted(&[
        ("crates/runner/afd_x", "afd_x", ""),
        ("crates/daemon/afd_y", "afd_z", ""),
        ("crates/protocol/main", "af_bin", ""),
        ("tools/af_w", "af_w", ""),
        ("crates/daemon/main", "agentsfleetd", ""),
        ("crates/guest/main", "agentsfleet_guest", ""),
        ("crates/guest/afr_g", "afr_g", ""),
        ("crates/runner/afg_r", "afg_r", ""),
    ]);
    assert_eq!(
        folders(&workspace),
        [
            "af_bin (crates/protocol/main): main/ holds the runner's or the daemon's binary",
            "af_w (tools/af_w): sits in no layer folder under crates/",
            "afd_x (crates/runner/afd_x): the prefix is not the layer's",
            "afd_z (crates/daemon/afd_y): the folder is not the crate's name",
            "afg_r (crates/runner/afg_r): the prefix is not the layer's",
            "afr_g (crates/guest/afr_g): the prefix is not the layer's",
            "agentsfleet_guest (crates/guest/main): main/ holds the runner's or the daemon's binary",
        ]
    );
}
