//! Random changes on a real kernel: a save that reads only what the watch
//! reports answers what a save that reads every entry answers.

use std::fs::{self, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use af_guest_wire::protocol::MAX_FRAME_BYTES;
use af_guest_wire::tree::{QuiesceWalk, Quiesces};
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use proptest::prelude::*;

use super::{PAST_A_TICK, Watched};

/// One change a tenant makes, by the workspace paths it names.
#[derive(Debug, Clone)]
enum Change {
    Write(PathBuf, usize),
    Append(PathBuf),
    Truncate(PathBuf),
    Chmod(PathBuf, u32),
    Rename(PathBuf, PathBuf),
    Delete(PathBuf),
    MakeDirectories(PathBuf),
    RemoveAll(PathBuf),
    Link(PathBuf, PathBuf),
    Symlink(PathBuf),
}

/// A path of one to three names out of three, so changes collide.
fn path() -> impl Strategy<Value = PathBuf> {
    prop::collection::vec(prop::sample::select(vec!["a", "b", "c"]), 1..=3)
        .prop_map(|names| names.iter().collect())
}

fn change() -> impl Strategy<Value = Change> {
    let mode = prop::sample::select(vec![0o600_u32, 0o644, 0o700, 0o755]);
    prop_oneof![
        4 => (path(), 0..64_usize).prop_map(|(at, bytes)| Change::Write(at, bytes)),
        2 => path().prop_map(Change::Append),
        1 => path().prop_map(Change::Truncate),
        2 => (path(), mode).prop_map(|(at, mode)| Change::Chmod(at, mode)),
        3 => (path(), path()).prop_map(|(from, to)| Change::Rename(from, to)),
        2 => path().prop_map(Change::Delete),
        3 => path().prop_map(Change::MakeDirectories),
        2 => path().prop_map(Change::RemoveAll),
        2 => (path(), path()).prop_map(|(from, to)| Change::Link(from, to)),
        1 => path().prop_map(Change::Symlink),
    ]
}

/// Makes `change` under `root`; one the file system refuses changes nothing.
fn make(root: &Path, change: &Change) {
    // Never through a link: its target is nowhere.
    let no_follow = rustix::fs::OFlags::NOFOLLOW.bits().cast_signed();
    let open = |options: &mut OpenOptions, at: &Path| {
        options.custom_flags(no_follow).open(root.join(at)).ok()
    };
    let _refused = match change {
        Change::Write(at, bytes) => open(
            OpenOptions::new().write(true).create(true).truncate(true),
            at,
        )
        .and_then(|mut file| file.write_all(&vec![b'w'; *bytes]).ok()),
        Change::Append(at) => {
            open(OpenOptions::new().append(true), at).and_then(|mut file| file.write_all(b"+").ok())
        }
        Change::Truncate(at) => {
            open(OpenOptions::new().write(true), at).and_then(|file| file.set_len(1).ok())
        }
        Change::Chmod(at, mode) => {
            // A directory stays one the walk can enter.
            let mode = mode | if root.join(at).is_dir() { 0o700 } else { 0 };
            fs::set_permissions(root.join(at), Permissions::from_mode(mode)).ok()
        }
        Change::Rename(from, to) => fs::rename(root.join(from), root.join(to)).ok(),
        Change::Delete(at) => fs::remove_file(root.join(at)).ok(),
        Change::MakeDirectories(at) => fs::create_dir_all(root.join(at)).ok(),
        Change::RemoveAll(at) => fs::remove_dir_all(root.join(at)).ok(),
        Change::Link(from, to) => fs::hard_link(root.join(from), root.join(to)).ok(),
        Change::Symlink(at) => std::os::unix::fs::symlink("nowhere", root.join(at)).ok(),
    };
}

/// What two walks of one tree must agree on: everything but how many
/// entries each read, and why.
fn answer(walked: &QuiesceWalk) -> (bool, &[PathBuf], &[String], u64) {
    (
        walked.delta,
        &walked.roots,
        &walked.removed,
        walked.changed_bytes,
    )
}

proptest! {
    // Each save waits out a clock tick, so fewer cases than the default
    // keep the run to seconds; a failure prints its shrunk input, and no
    // file of them is kept beside the source.
    #![proptest_config(ProptestConfig {
        cases: 48,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Two records of one workspace, one reading every entry at each save
    /// and one reading only what the kernel reported, answer the same,
    /// save after save, committed or not.
    #[test]
    fn a_walk_of_what_the_watch_reports_answers_what_a_whole_walk_answers(
        first in prop::collection::vec(change(), 0..24),
        saves in prop::collection::vec(
            (prop::collection::vec(change(), 0..12), prop::bool::weighted(0.7)),
            1..5,
        ),
    ) {
        let Some(watched) = Watched::start(None) else {
            return Ok(());
        };
        let dir = Dir::open_ambient_dir(&watched.workspace, ambient_authority()).unwrap();
        for change in &first {
            make(&watched.workspace, change);
        }
        std::thread::sleep(PAST_A_TICK);
        let (mut whole, mut tracked) = (Quiesces::default(), Quiesces::default());
        let every = whole.walk(&dir, None, MAX_FRAME_BYTES).unwrap();
        let only = tracked
            .walk_tracked(&dir, None, MAX_FRAME_BYTES, &watched.watch)
            .unwrap();
        whole.release(every.quiesce, Some("g0")).unwrap();
        tracked.release(only.quiesce, Some("g0")).unwrap();
        let mut parent = "g0".to_owned();
        for (number, (changes, commits)) in saves.iter().enumerate() {
            for change in changes {
                make(&watched.workspace, change);
            }
            std::thread::sleep(PAST_A_TICK);
            let every = whole.walk(&dir, Some(&parent), MAX_FRAME_BYTES).unwrap();
            let only = tracked
                .walk_tracked(&dir, Some(&parent), MAX_FRAME_BYTES, &watched.watch)
                .unwrap();
            prop_assert_eq!(only.whole, None, "the walk read only what was reported");
            prop_assert_eq!(answer(&only), answer(&every));
            let generation = commits.then(|| format!("g{}", number + 1));
            whole.release(every.quiesce, generation.as_deref()).unwrap();
            tracked.release(only.quiesce, generation.as_deref()).unwrap();
            parent = generation.unwrap_or(parent);
        }
    }
}
