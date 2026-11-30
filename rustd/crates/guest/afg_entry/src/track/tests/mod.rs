//! The watch on a real kernel: what it reports for each change, and that a
//! walk of what it reports answers what a walk of every entry answers.
//!
//! A group that marks a file system needs user 0's capabilities, so each
//! test first holds the watch to that: started as user 0, refused otherwise.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use af_guest_wire::tree::{Touched, Tracked, Tracker as _, Whole};

use super::Watch;

mod changes;
mod failures;
mod held;

/// Longer than the coarse clock file times come from takes to tick, so a
/// walk's tick falls after every change before it.
pub(super) const PAST_A_TICK: Duration = Duration::from_millis(20);

/// One watched workspace at a time: a watch hears its whole file system,
/// which these tests share, so one test's changes would reach another's
/// watch and one's flood would overflow them all.
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A workspace on a scratch directory's file system, watched; none when the
/// kernel refuses the watch, which it must exactly when not user 0.
pub(super) struct Watched {
    pub(super) scratch: tempfile::TempDir,
    pub(super) workspace: PathBuf,
    pub(super) watch: Watch,
    _alone: MutexGuard<'static, ()>,
}

impl Watched {
    pub(super) fn start(leaf: Option<&Path>) -> Option<Self> {
        let alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let scratch = tempfile::tempdir().unwrap();
        let workspace = scratch.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        let watch = Watch::over(&mount_of(scratch.path()), &workspace, leaf);
        assert_eq!(
            watch.is_ok(),
            rustix::process::geteuid().is_root(),
            "a file system is watched by user 0 alone: {watch:?}"
        );
        Some(Self {
            watch: watch.ok()?,
            workspace,
            scratch,
            _alone: alone,
        })
    }

    /// Everything reported since the last drain.
    pub(super) fn drained(&self) -> Vec<Touched> {
        let drained = self.watch.touched();
        assert!(
            matches!(drained, Tracked::Touched(_)),
            "the watch lost events: {drained:?}"
        );
        match drained {
            Tracked::Touched(touched) => touched,
            Tracked::Lost(_) => Vec::new(),
        }
    }

    /// What the last changes reported for `path`: whether its name was
    /// rebound, and whether its inode was named too. None when unreported.
    pub(super) fn reported(touched: &[Touched], path: &str) -> Option<(bool, bool)> {
        let named: Vec<_> = touched
            .iter()
            .filter(|one| one.path.as_deref() == Some(Path::new(path)))
            .collect();
        (!named.is_empty()).then(|| {
            (
                named.iter().any(|one| one.bound),
                named.iter().any(|one| one.inode.is_some()),
            )
        })
    }
}

/// The directory `path`'s file system is mounted at.
fn mount_of(path: &Path) -> PathBuf {
    let device = fs::metadata(path).unwrap().dev();
    path.ancestors()
        .take_while(|above| fs::metadata(above).is_ok_and(|found| found.dev() == device))
        .last()
        .unwrap()
        .to_owned()
}

#[test]
fn each_change_is_reported_by_the_path_it_touched() {
    let Some(watched) = Watched::start(None) else {
        return;
    };
    let at = |path: &str| watched.workspace.join(path);
    fs::create_dir_all(at("d/sub")).unwrap();
    fs::write(at("d/file"), b"one").unwrap();
    fs::write(at("d/sub/deep"), b"one").unwrap();
    fs::write(at("moved"), b"one").unwrap();
    let _setup = watched.drained();

    fs::write(at("d/file"), b"two").unwrap();
    fs::write(at("fresh"), b"new").unwrap();
    fs::rename(at("moved"), at("d/landed")).unwrap();
    fs::set_permissions(
        at("d/sub"),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    File::options()
        .write(true)
        .open(at("d/sub/deep"))
        .unwrap()
        .set_len(0)
        .unwrap();
    let touched = watched.drained();
    fs::remove_dir_all(at("d")).unwrap();
    let removed = watched.drained();

    let reported = |path: &str| Watched::reported(&touched, path);
    assert_eq!(reported("d/file"), Some((false, false)), "rewritten");
    assert_eq!(reported("fresh"), Some((true, false)), "made, then written");
    assert_eq!(reported("moved"), Some((true, false)), "one end of a move");
    assert_eq!(reported("d/landed"), Some((true, false)), "and the other");
    assert_eq!(reported("d/sub"), Some((false, false)), "its mode set");
    assert_eq!(reported("d/sub/deep"), Some((false, false)), "cut short");
    // What a removed directory held is named through a directory that is
    // gone, so only its own name is reported, through the one above it.
    let paths: Vec<_> = removed.iter().filter_map(|one| one.path.clone()).collect();
    assert_eq!(paths, [PathBuf::from("d")]);
    assert_eq!(Watched::reported(&removed, "d"), Some((true, false)));
}

#[test]
fn a_file_with_another_name_is_reported_by_its_inode() {
    let Some(watched) = Watched::start(None) else {
        return;
    };
    let at = |path: &str| watched.workspace.join(path);
    fs::write(at("first"), b"one").unwrap();
    let inode = fs::metadata(at("first")).unwrap().ino();
    let _setup = watched.drained();

    fs::hard_link(at("first"), at("second")).unwrap();
    let linked = watched.drained();
    fs::write(at("second"), b"two").unwrap();
    let written = watched.drained();
    // Written through a name that is then removed, while it is still open.
    let mut open = OpenOptions::new().append(true).open(at("second")).unwrap();
    fs::remove_file(at("second")).unwrap();
    let _unlinked = watched.drained();
    open.write_all(b"three").unwrap();
    let through_a_removed_name = watched.drained();

    assert!(
        linked.iter().any(|one| one.inode == Some(inode)),
        "a new name moves the link count: {linked:?}"
    );
    assert_eq!(Watched::reported(&written, "second"), Some((false, true)));
    assert!(
        through_a_removed_name
            .iter()
            .any(|one| one.inode == Some(inode) || one.path.as_deref() == Some(Path::new("first"))),
        "the name it still has is read again: {through_a_removed_name:?}"
    );
}

#[test]
fn what_is_touched_outside_the_workspace_is_dropped_unless_it_has_a_name_inside() {
    let Some(watched) = Watched::start(None) else {
        return;
    };
    let outside = watched.scratch.path().join("tmp");
    fs::create_dir(&outside).unwrap();
    fs::write(watched.workspace.join("inside"), b"one").unwrap();
    let inode = fs::metadata(watched.workspace.join("inside"))
        .unwrap()
        .ino();
    let _setup = watched.drained();

    fs::write(outside.join("scratch"), b"noise").unwrap();
    let noise = watched.drained();
    fs::hard_link(watched.workspace.join("inside"), outside.join("linked")).unwrap();
    let _linked = watched.drained();
    fs::write(outside.join("linked"), b"two").unwrap();
    let through_the_outside_name = watched.drained();

    assert_eq!(noise, []);
    assert_eq!(
        through_the_outside_name,
        [Touched {
            path: None,
            inode: Some(inode),
            bound: false,
            held: false,
        }]
    );
}

#[test]
fn a_queue_past_the_kernels_bound_is_reported_as_overflowed_once() {
    let Some(watched) = Watched::start(None) else {
        return;
    };
    let bound: usize = fs::read_to_string("/proc/sys/fs/fanotify/max_queued_events")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    for index in 0..=bound {
        File::create(watched.workspace.join(format!("f-{index}"))).unwrap();
    }

    let overflowed = watched.watch.touched();
    fs::write(watched.workspace.join("after"), b"x").unwrap();
    let after = watched.drained();

    assert!(matches!(overflowed, Tracked::Lost(Whole::Overflowed)));
    assert_eq!(Watched::reported(&after, "after"), Some((true, false)));
}
