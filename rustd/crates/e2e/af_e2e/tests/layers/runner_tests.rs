//! What the runner, the guest and the engine crates may name: the guest only
//! in a dev table, no datastore client, one engine seam, and a release build
//! with default features off.

use std::collections::BTreeSet;

use crate::release::{defaulted_builds, release_runner_guests, runner_datastores};
use crate::rules::{ENGINE_PREFIX, engine_edges, layer_edges};
use crate::workspace::{Workspace, planted, read, rustd};

#[test]
fn the_runner_reaches_guest_only_in_a_dev_table() {
    let workspace = planted(&[
        ("crates/guest/afg_x", "afg_x", ""),
        (
            "crates/runner/afr_tools",
            "afr_tools",
            "[dev-dependencies]\nafg_x.workspace = true\n",
        ),
        (
            "crates/runner/afr_supervisor",
            "afr_supervisor",
            "[target.'cfg(unix)'.dependencies]\nafg_x.workspace = true\n",
        ),
        (
            "crates/daemon/afd_d",
            "afd_d",
            "[dev-dependencies]\nafg_x.workspace = true\n",
        ),
        (
            "crates/protocol/af_p",
            "af_p",
            "[build-dependencies]\nafg_x.workspace = true\n",
        ),
        (
            "crates/e2e/af_e",
            "af_e",
            "[dev-dependencies]\nafg_x.workspace = true\n",
        ),
    ]);
    assert_eq!(
        layer_edges(&workspace),
        [
            "af_p (crates/protocol/af_p) Build → afg_x (crates/guest/afg_x): a crate depends on its own layer or a lower one",
            "afd_d (crates/daemon/afd_d) Dev → afg_x (crates/guest/afg_x): daemon/ never depends on guest/",
            "afr_supervisor (crates/runner/afr_supervisor) Normal → afg_x (crates/guest/afg_x): runner/ reaches guest/ only in a dev table",
        ]
    );
}

#[test]
fn the_released_runner_links_no_guest_crate() {
    let violations = release_runner_guests(&Workspace::load());
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn a_released_runner_reaching_a_guest_crate_is_named() {
    let runner = |dependencies: &str| {
        planted(&[
            ("crates/runner/main", "agentsfleet_runner", dependencies),
            (
                "crates/runner/afr_tools",
                "afr_tools",
                "[features]\nlive = [\"dep:afg_x\"]\n[dependencies]\nafg_x = { workspace = true, optional = true }\n",
            ),
            ("crates/guest/afg_x", "afg_x", ""),
        ])
    };
    // A guest crate behind a default feature: a release build turns no
    // feature on, so it links neither the crate nor the agent.
    let defaulted = runner(
        "[features]\ndefault = [\"served\"]\nserved = [\"dep:afg_x\"]\n[dependencies]\nafg_x = { workspace = true, optional = true }\n",
    );
    assert_eq!(release_runner_guests(&defaulted), Vec::<String>::new());
    let required = runner("[dependencies]\nafg_x.workspace = true\n");
    assert_eq!(
        release_runner_guests(&required),
        ["agentsfleet_runner's release build reaches afg_x: agentsfleet_runner → afg_x"]
    );
    let forwarded =
        runner("[dependencies]\nafr_tools = { workspace = true, features = [\"live\"] }\n");
    assert_eq!(
        release_runner_guests(&forwarded),
        [
            "agentsfleet_runner's release build reaches afg_x: agentsfleet_runner → afr_tools → afg_x"
        ]
    );
}

#[test]
fn every_release_candidate_build_turns_off_default_features() {
    let root = rustd();
    let recipe = read(
        &root
            .parent()
            .expect("rustd/ sits in the repository")
            .join("scripts/build-candidate.sh"),
    );
    assert!(recipe.contains("cargo build"), "the recipe builds");
    let defaulted = defaulted_builds(&recipe);
    assert!(defaulted.is_empty(), "{defaulted:#?}");
}

#[test]
fn a_release_build_with_default_features_is_named() {
    let recipe = "  cargo build --profile dist -p a --no-default-features\n  (cd rustd && cargo build --profile dist -p b)\n";
    assert_eq!(
        defaulted_builds(recipe),
        ["(cd rustd && cargo build --profile dist -p b)"]
    );
}

/// The host's probe asks its kernel whether it can build the guest's Landlock
/// ruleset, and the guest builds it; the runner links no guest crate, so each
/// names the interface version, and this holds them to one.
#[cfg(target_os = "linux")]
#[test]
fn the_host_probe_and_the_guest_ruleset_name_one_landlock_abi() {
    assert_eq!(
        afr_engine_firecracker::LANDLOCK_ABI,
        afg_confine::LANDLOCK_ABI
    );
}

#[test]
fn only_the_runner_binary_and_e2e_name_an_engine_crate() {
    let violations = engine_edges(&Workspace::load());
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn an_engine_crate_named_by_the_supervisor_or_another_engine_is_refused() {
    let workspace = planted(&[
        (
            "crates/runner/afr_supervisor",
            "afr_supervisor",
            "[dependencies]\nafr_engine.workspace = true\n[dev-dependencies]\nafr_engine_x.workspace = true\n",
        ),
        (
            "crates/runner/afr_engine_a",
            "afr_engine_a",
            "[target.'cfg(unix)'.dependencies]\nafr_engine_b.workspace = true\n",
        ),
        (
            "crates/runner/main",
            "agentsfleet_runner",
            "[dependencies]\nafr_engine_a = { workspace = true, optional = true }\n",
        ),
        ("crates/runner/afr_engine_b", "afr_engine_b", ""),
        ("crates/runner/afr_engine_x", "afr_engine_x", ""),
    ]);
    assert_eq!(
        engine_edges(&workspace),
        [
            "afr_engine_a (crates/runner/afr_engine_a) Normal → afr_engine_b: no engine crate depends on another",
            "afr_supervisor (crates/runner/afr_supervisor) Dev → afr_engine_x: only agentsfleet_runner and af_e2e name an engine crate",
        ]
    );
}

#[test]
fn the_supervisor_names_the_seam_alone() {
    const BUILDING_BLOCKS: [&str; 3] = ["afr_image", "afr_firewall", "afr_cgroup"];
    let workspace = Workspace::load();
    let supervisor = workspace
        .members
        .get("afr_supervisor")
        .expect("the supervisor is a member");
    let named: BTreeSet<&str> = supervisor
        .deps
        .iter()
        .map(|dep| dep.name.as_str())
        .collect();
    assert!(named.contains("afr_engine"), "{named:?}");
    let beyond: Vec<&&str> = named
        .iter()
        .filter(|name| name.starts_with(ENGINE_PREFIX) || BUILDING_BLOCKS.contains(name))
        .collect();
    assert!(beyond.is_empty(), "{beyond:?}");
}

#[test]
fn the_runner_graph_names_no_datastore_client() {
    let violations = runner_datastores(&Workspace::load());
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn a_runner_crate_enabling_af_core_sqlx_is_refused() {
    let workspace = planted(&[
        (
            "crates/runner/main",
            "agentsfleet_runner",
            "[dependencies]\nafr_x.workspace = true\n",
        ),
        (
            "crates/runner/afr_x",
            "afr_x",
            "[features]\nstore = [\"af_core/sqlx\"]\n[dependencies]\naf_core = { workspace = true, features = [\"sqlx\"] }\nasync-nats.workspace = true\n",
        ),
        (
            "crates/foundation/af_core",
            "af_core",
            "[features]\nsqlx = [\"dep:sqlx\"]\n[dependencies]\nsqlx = { workspace = true, optional = true }\n",
        ),
    ]);
    assert_eq!(
        runner_datastores(&workspace),
        [
            "afr_x turns on af_core's sqlx feature",
            "afr_x names async-nats",
            "afr_x's feature store turns on af_core/sqlx",
        ]
    );
}
