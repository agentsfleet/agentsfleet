//! One identifier builds one sandbox: of many callers preparing it at once,
//! one builds under it and every other is refused naming it.
//!
//! A build starts its formatter as a child process, and until that child
//! executes it holds every descriptor of the process that started it, so a
//! sibling test's pipe or socket would close late. This suite holds one test
//! and owns its binary.
#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_guest_wire::Sizes;
use afr_engine::{DEFAULT_READY_TIMEOUT, Engine as _, Limits, Sandbox, SandboxSpec};
use afr_engine_firecracker::{
    Binaries, DISK_OVERCOMMIT, FIRST_JAIL_ID, FirecrackerConfig, FirecrackerEngine,
    FirecrackerTuning, MEMORY_OVERCOMMIT, MONITOR_OVERHEAD_BYTES, WRITE_CACHE_BYTES,
};
use afr_image::{HostTools, Toolbox};
use rustix::fs::{CWD, FileType, Mode};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

/// The sandbox every caller prepares.
const ID: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000001";
/// What every caller but the one building is told.
const ALREADY_LIVE: &str = "sandbox 0198f0c2-7a3e-7c1d-9b2e-000000000001 is already live";
/// How many callers prepare the one identifier at once.
const CALLERS: usize = 100;
/// A formatter that formats nothing, successfully.
const FORMATS_NOTHING: &str = "/usr/bin/true";
/// A guest small enough that a host short of memory or disk still admits
/// every caller, so only the identifier refuses one.
const SMALL: Limits = Limits {
    memory_bytes: 1 << 20,
    disk_bytes: 1 << 20,
    ..Limits::DEFAULT
};

/// A guest's initial file system that no read of finishes: a pipe held open,
/// so the one build that reaches it stays in flight, as a build waiting on
/// its guest does, while every other caller asks.
///
/// Dropped, it is unlinked and then closed. A build reading it sees its end
/// and one arriving later finds no file, so neither outlives the test.
#[derive(Debug)]
struct Unanswered {
    path: PathBuf,
    _held: fs::File,
}

impl Unanswered {
    fn at(path: PathBuf) -> Self {
        rustix::fs::mknodat(CWD, &path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        // For reading and writing: a pipe that has a writer opens for its
        // reader at once, and the reader then waits for the writer to close.
        let held = fs::File::options()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        Self { path, _held: held }
    }
}

impl Drop for Unanswered {
    fn drop(&mut self) {
        // Before the handle closes: a reader that opens a pipe with no
        // writer waits for one, and none would come.
        drop(fs::remove_file(&self.path));
    }
}

/// The engine's tuning as a runner's file sets it by default, for [`SMALL`]
/// guests booted from `initrd`.
fn tuning(initrd: PathBuf) -> FirecrackerTuning {
    FirecrackerTuning {
        binaries: Binaries {
            initrd,
            ..Binaries::default()
        },
        first_jail_id: FIRST_JAIL_ID,
        ready_timeout: DEFAULT_READY_TIMEOUT,
        io_bytes_per_second: afr_cgroup::DEFAULT_IO_BYTES_PER_SECOND,
        sizes: Sizes::DEFAULT,
        limits: SMALL,
        memory_overcommit: MEMORY_OVERCOMMIT,
        disk_overcommit: DISK_OVERCOMMIT,
        monitor_overhead_bytes: MONITOR_OVERHEAD_BYTES,
        write_cache_bytes: WRITE_CACHE_BYTES,
        warm_pool: 0,
        ..FirecrackerTuning::default()
    }
}

/// [`CALLERS`] callers released together, each preparing `id` on `engine` as
/// a run does: granted first, then built.
fn prepared_together(
    engine: &Arc<FirecrackerEngine>,
    id: &Uuid7,
) -> JoinSet<afr_engine::Result<Box<dyn Sandbox>>> {
    let start = Arc::new(Barrier::new(CALLERS));
    let mut callers = JoinSet::new();
    for _caller in 0..CALLERS {
        let (engine, id, start) = (Arc::clone(engine), id.clone(), Arc::clone(&start));
        callers.spawn(async move {
            start.wait().await;
            let spec = SandboxSpec::granted_by(engine.as_ref(), &id, SMALL)?;
            engine.prepare(spec).await
        });
    }
    callers
}

/// A hundred callers released together prepare one identifier. One makes the
/// sandbox's directory and builds under it, and each of the other ninety-nine
/// is refused naming it while that build is still in flight. The build stands
/// at its guest's initial file system: booting it takes KVM, which only the
/// kernel lane has.
#[tokio::test(flavor = "multi_thread")]
async fn of_a_hundred_prepares_for_one_id_one_builds_and_the_rest_are_refused_naming_it() {
    let root = tempfile::tempdir().unwrap();
    let initrd = Unanswered::at(root.path().join("guest.cpio"));
    let runs = root.path().join("runs");
    let config = FirecrackerConfig {
        tuning: tuning(initrd.path.clone()),
        toolbox: Arc::new(Toolbox::at(
            root.path().join("toolbox"),
            "digest".to_owned(),
        )),
        cgroup_root: root.path().join("cgroup"),
        state_dir: runs.clone(),
        tools: HostTools {
            mke2fs: FORMATS_NOTHING.into(),
        },
    };
    let engine = Arc::new(FirecrackerEngine::new(config).unwrap());
    let admitted = engine.admission_bound().unwrap().sandboxes_max;
    assert!(
        usize::try_from(admitted).unwrap() >= CALLERS,
        "the bound must refuse no caller, and this host admits {admitted}"
    );

    let mut callers = prepared_together(&engine, &Uuid7::parse(ID).unwrap());
    for _refused in 1..CALLERS {
        let refused = callers.join_next().await.unwrap().unwrap().unwrap_err();
        assert_eq!(refused.detail(), ALREADY_LIVE);
    }

    assert_eq!(callers.len(), 1, "the hundredth is still building");
    let built: Vec<_> = fs::read_dir(&runs)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(built, [ID], "one sandbox, under the identifier");
}
