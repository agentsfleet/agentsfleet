#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]
//! Building a sandbox on a host with no microVM to boot: every refusal on the
//! way leaves no directory behind, and the engine's sweep removes what it is
//! asked to and counts what it cannot.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::runner::SandboxEngine;
use afr_engine::{
    Engine as _, Environment, FileSnapshots, Generation, Limits, Root, SandboxSpec, Sweep,
};
use afr_image::{HostTools, Toolbox};

use super::tests::tuning;
use super::{FirecrackerConfig, FirecrackerEngine, Kept, Plan, Reach};
use crate::config::Binaries;

/// A sandbox the engine builds, and one beside it.
pub(super) const ID: &str = "0198f0c2-7a3e-7c1d-9b2e-0000000000a1";
const OTHER: &str = "0198f0c2-7a3e-7c1d-9b2e-0000000000a2";
/// A formatter that formats nothing, successfully, and one that fails.
const FORMATS_NOTHING: &str = "/usr/bin/true";
const FORMAT_FAILS: &str = "/usr/bin/false";
/// A guest small enough that any host admits it.
const SMALL: Limits = Limits {
    memory_bytes: 1 << 20,
    disk_bytes: 1 << 20,
    ..Limits::DEFAULT
};

/// What an engine over the state directory `root/runs` is built from, its
/// images formatted by `mke2fs`, its guest's initial file system at
/// `root/guest.cpio`, which is there only when a test writes it.
pub(super) fn config(root: &Path, mke2fs: &str) -> FirecrackerConfig {
    FirecrackerConfig {
        tuning: crate::config::FirecrackerTuning {
            binaries: Binaries {
                initrd: root.join("guest.cpio"),
                ..Binaries::default()
            },
            limits: SMALL,
            ..tuning()
        },
        toolbox: Arc::new(Toolbox::at(root.join("toolbox"), "digest".to_owned())),
        cgroup_root: root.join("cgroup"),
        state_dir: root.join("runs"),
        tools: HostTools {
            mke2fs: mke2fs.into(),
        },
    }
}

/// An engine built from [`config`].
pub(super) fn engine(root: &Path, mke2fs: &str) -> FirecrackerEngine {
    FirecrackerEngine::new(config(root, mke2fs)).unwrap()
}

/// What a sandbox `id` of `engine` keeps across a park, over the host's own
/// state directory, with nothing booted.
pub(super) fn kept(engine: &FirecrackerEngine, id: &str) -> Kept {
    let id = Uuid7::parse(id).unwrap();
    let layout = engine.shared.layout(&id);
    Kept {
        granted: engine.grant(SMALL).unwrap(),
        environment: Environment {
            engine: SandboxEngine::Firecracker,
            root: Root::Toolbox {
                digest: "digest".into(),
            },
            guest_agent: None,
        },
        plan: Plan {
            generation: Generation(0),
            reach: Reach::Isolated,
        },
        snapshots: FileSnapshots::new(None, layout.dir().to_owned()),
        layout,
        id,
    }
}

/// A formatter that fails refuses the build with its own report, and the
/// sandbox's directory, made for the image, is gone with it.
#[tokio::test]
async fn a_build_whose_image_will_not_format_is_refused_and_leaves_no_directory() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), FORMAT_FAILS);
    let id = Uuid7::parse(ID).unwrap();
    let capture = Capture::install();

    let refused = engine
        .prepare(SandboxSpec::granted_by(&engine, &id, SMALL).unwrap())
        .await
        .err()
        .unwrap();

    assert!(
        refused.detail().contains("mke2fs exited with"),
        "{}",
        refused.detail()
    );
    assert!(!root.path().join("runs").join(ID).exists());
    assert!(
        capture
            .only("sandbox_prepare_failed")
            .field("reason")
            .is_some_and(|reason| reason.contains("mke2fs exited with"))
    );
}

/// A guest whose initial file system the host cannot read is no guest to
/// build: the read's own failure comes back, and the directory is removed.
#[tokio::test]
async fn a_build_whose_guest_agent_cannot_be_read_is_refused_and_leaves_no_directory() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), FORMATS_NOTHING);
    let id = Uuid7::parse(ID).unwrap();

    let refused = engine
        .prepare(SandboxSpec::granted_by(&engine, &id, SMALL).unwrap())
        .await
        .err()
        .unwrap();

    assert_eq!(refused.detail(), "an input/output call failed");
    assert!(!root.path().join("runs").join(ID).exists());
}

/// A boot that fails after the sandbox's directory and image are made
/// releases what it took and removes the directory, so the identifier builds
/// again: with every jail user held the boot fails at its first step, and the
/// second ask meets the same refusal, never "already live".
#[tokio::test]
async fn a_boot_that_fails_releases_what_it_took_and_frees_the_identifier() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path(), FORMATS_NOTHING);
    // The one user below `(uid_t) -1`, so this host hands out a single jail.
    config.tuning.first_jail_id = u32::MAX - 1;
    let engine = FirecrackerEngine::new(config).unwrap();
    fs::write(root.path().join("guest.cpio"), b"an initial file system").unwrap();
    let id = Uuid7::parse(ID).unwrap();
    let held = engine.shared.jails.claim().unwrap();
    let sentence = "every jail user of this host is held by a microVM";

    let first = engine
        .prepare(SandboxSpec::granted_by(&engine, &id, SMALL).unwrap())
        .await
        .err()
        .unwrap();
    let second = engine
        .prepare(SandboxSpec::granted_by(&engine, &id, SMALL).unwrap())
        .await
        .err()
        .unwrap();

    assert_eq!(first.detail(), sentence);
    assert_eq!(second.detail(), sentence);
    assert!(!root.path().join("runs").join(ID).exists());
    drop(held);
}

/// A state directory that is gone under a serving engine fails the build
/// with the file system's own reason, not with "already live".
#[tokio::test]
async fn a_build_whose_state_directory_vanished_fails_with_the_file_systems_reason() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), FORMATS_NOTHING);
    let id = Uuid7::parse(ID).unwrap();
    fs::remove_dir_all(root.path().join("runs")).unwrap();

    let refused = engine
        .prepare(SandboxSpec::granted_by(&engine, &id, SMALL).unwrap())
        .await
        .err()
        .unwrap();

    assert_eq!(refused.detail(), "an input/output call failed");
    let cause = std::error::Error::source(&refused)
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .map(std::io::Error::kind);
    assert_eq!(cause, Some(std::io::ErrorKind::NotFound));
}

/// A sweep of one sandbox removes its directory alone; a sweep of leftovers
/// removes every sandbox directory and nothing else the state directory
/// holds. Each says how many it destroyed.
#[tokio::test]
async fn a_sweep_removes_the_sandboxes_it_is_asked_for_and_counts_them() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), FORMATS_NOTHING);
    let runs = root.path().join("runs");
    for name in [ID, OTHER, "not-a-sandbox"] {
        fs::create_dir(runs.join(name)).unwrap();
    }
    let other = Uuid7::parse(OTHER).unwrap();

    let one = engine.sweep(Sweep::Sandbox(&other)).await.unwrap();
    let beside = (runs.join(ID).exists(), runs.join(OTHER).exists());
    let rest = engine.sweep(Sweep::Leftovers).await.unwrap();

    assert_eq!((one.destroyed, one.left, beside), (1, 0, (true, false)));
    assert_eq!((rest.destroyed, rest.left), (1, 0));
    assert!(!runs.join(ID).exists());
    assert!(runs.join("not-a-sandbox").exists());
}

/// A sandbox whose cgroup will not go is counted as left and logged under
/// its identifier, its directory kept for the next sweep, and the sweep goes
/// on to the sandboxes beside it.
#[tokio::test]
async fn a_sweep_that_cannot_remove_a_sandbox_counts_it_left_and_says_which() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), FORMATS_NOTHING);
    let runs = root.path().join("runs");
    fs::create_dir(runs.join(ID)).unwrap();
    fs::create_dir(runs.join(OTHER)).unwrap();
    // A plain directory takes the kill file the sweep writes, then refuses
    // to be removed with it inside.
    fs::create_dir_all(root.path().join("cgroup").join(ID)).unwrap();
    let capture = Capture::install();

    let swept = engine.sweep(Sweep::Leftovers).await.unwrap();

    assert_eq!((swept.destroyed, swept.left), (1, 1));
    assert!(runs.join(ID).exists(), "kept for the next sweep");
    assert!(!runs.join(OTHER).exists());
    assert_eq!(
        capture.only("sandbox_sweep_failed").field("sandbox_id"),
        Some(ID)
    );
}
