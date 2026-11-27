//! A walk of what was touched answers what a walk of every entry answers,
//! over random changes to one workspace, save after save.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::path::PathBuf;

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use proptest::prelude::*;

use super::super::identity;
use super::super::model_tests::{Change, Tenant, change};
use super::{QuiesceWalk, Quiesces};
use crate::protocol::MAX_FRAME_BYTES;
use crate::tree::{Tracked, Whole};

fn workspace() -> (tempfile::TempDir, Dir) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();
    (scratch, dir)
}

/// One save: the changes before it, whether its walk begins on a tick from
/// before them, the frame its answer travels in, and whether it commits.
#[derive(Debug, Clone)]
struct Save {
    changes: Vec<Change>,
    early_tick: bool,
    small_frame: bool,
    commits: bool,
}

fn save() -> impl Strategy<Value = Save> {
    (
        prop::collection::vec(change(), 0..12),
        any::<bool>(),
        prop::bool::weighted(0.1),
        prop::bool::weighted(0.7),
    )
        .prop_map(|(changes, early_tick, small_frame, commits)| Save {
            changes,
            early_tick,
            small_frame,
            commits,
        })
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
    // A failure prints its shrunk input; no file of them is kept beside the
    // source.
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Two records of one workspace, one reading every entry at each save
    /// and one reading only what the tenant's changes touched, answer the
    /// same and keep the same snapshot, save after save.
    #[test]
    fn a_tracked_walk_answers_what_a_whole_walk_answers(
        first in prop::collection::vec(change(), 0..24),
        saves in prop::collection::vec(save(), 1..6),
    ) {
        let (root, dir) = workspace();
        let mut tenant = Tenant::of(root.path());
        let (mut whole, mut tracked) = (Quiesces::default(), Quiesces::default());
        let _before_the_record = tenant.makes(&first);
        let mut tick = identity::tick();
        for quiesces in [&mut whole, &mut tracked] {
            let walked = quiesces
                .walk_at(&dir, None, MAX_FRAME_BYTES, Tracked::Touched(Vec::new()), tick)
                .unwrap();
            quiesces.release(walked.quiesce, Some("g0")).unwrap();
        }
        let mut parent = "g0".to_owned();
        for (number, save) in saves.iter().enumerate() {
            let before_changes = identity::tick();
            let touched = tenant.makes(&save.changes);
            tick = tick.max(if save.early_tick { before_changes } else { identity::tick() });
            let frame = if save.small_frame { 96 } else { MAX_FRAME_BYTES };
            let every = whole
                .walk_at(&dir, Some(&parent), frame, Tracked::Lost(Whole::Untracked), tick)
                .unwrap();
            let only = tracked
                .walk_at(&dir, Some(&parent), frame, Tracked::Touched(touched), tick)
                .unwrap();
            prop_assert_eq!(only.whole, None, "the walk read only what was touched");
            prop_assert_eq!(answer(&only), answer(&every));
            let generation = save.commits.then(|| format!("g{}", number + 1));
            whole.release(every.quiesce, generation.as_deref()).unwrap();
            tracked.release(only.quiesce, generation.as_deref()).unwrap();
            prop_assert_eq!(&tracked.committed, &whole.committed);
            parent = generation.unwrap_or(parent);
        }
    }
}
