use std::path::PathBuf;

use super::{Touch, Touched, Touches, Tracked, Tracker, Untracked, Whole};

/// `path` touched, with every flag clear.
fn at(path: &str) -> Touched {
    Touched {
        path: Some(PathBuf::from(path)),
        inode: None,
        bound: false,
        held: false,
    }
}

/// What `touches` keeps, as each path or inode and whether it is rebound.
fn kept(touches: &Touches) -> Vec<(Touch, bool)> {
    touches
        .kept
        .iter()
        .map(|(touch, mark)| (touch.clone(), mark.bound))
        .collect()
}

#[test]
fn every_reason_for_a_whole_walk_has_its_own_name() {
    let reasons = [
        (Whole::Untracked, "untracked"),
        (Whole::NoRecord, "no_record"),
        (Whole::Overflowed, "overflowed"),
        (Whole::TrackerFailed, "tracker_failed"),
        (Whole::Renewed, "renewed"),
        (Whole::Unordered, "unordered"),
        (Whole::ClockBack, "clock_back"),
        (Whole::Inconsistent, "inconsistent"),
    ];

    for (reason, name) in reasons {
        assert_eq!(reason.as_str(), name);
    }
}

#[test]
fn a_workspace_nothing_tracks_says_so_at_every_drain() {
    let drained = Untracked.touched();

    assert!(matches!(drained, Tracked::Lost(Whole::Untracked)));
}

#[test]
fn a_path_touched_twice_is_kept_once_and_stays_rebound() {
    let mut touches = Touches::default();
    let rebound = Touched {
        bound: true,
        inode: Some(7),
        ..at("a/b")
    };

    touches.take(0, Tracked::Touched(vec![rebound, at("a/b")]));

    let path = Touch::Path(PathBuf::from("a/b"));
    assert_eq!(kept(&touches), [(path, true), (Touch::Inode(7), true)]);
    assert_eq!(touches.lost(), None);
}

#[test]
fn what_a_walk_read_goes_when_its_quiesce_or_a_later_one_commits() {
    let mut touches = Touches::default();
    let held = Touched {
        held: true,
        ..at("held")
    };
    touches.take(3, Tracked::Touched(vec![at("read"), held]));

    touches.commit(2, 4);
    let after_an_earlier_quiesce = kept(&touches).len();
    touches.commit(3, 4);
    let after_its_own: Vec<_> = kept(&touches).into_iter().map(|(touch, _)| touch).collect();
    touches.commit(4, 5);

    assert_eq!(after_an_earlier_quiesce, 2, "quiesce 2 read neither");
    assert_eq!(
        after_its_own,
        [Touch::Path(PathBuf::from("held"))],
        "a held file waits for the quiesce after"
    );
    assert_eq!(kept(&touches), []);
}

#[test]
fn a_path_that_names_nothing_below_the_workspace_loses_the_record() {
    for outside in ["", "/absolute", "a/../b", "./a"] {
        let mut touches = Touches::default();

        touches.take(5, Tracked::Touched(vec![at(outside)]));

        assert_eq!(touches.lost(), Some(Whole::TrackerFailed), "{outside:?}");
        assert_eq!(kept(&touches), [], "{outside:?} is not kept");
    }
}

#[test]
fn a_loss_stands_until_a_quiesce_walked_after_it_commits() {
    let mut touches = Touches::default();
    touches.take(5, Tracked::Lost(Whole::Overflowed));

    touches.commit(4, 6);
    let before = touches.lost();
    // An older loss never replaces one a later quiesce must clear.
    touches.lose(3, Whole::Renewed);
    let still = touches.lost();
    touches.commit(5, 6);

    assert_eq!(before, Some(Whole::Overflowed));
    assert_eq!(still, Some(Whole::Overflowed));
    assert_eq!(touches.lost(), None);
}

#[test]
fn a_commit_behind_a_newer_one_loses_the_record_until_a_new_walk_commits() {
    let mut touches = Touches::default();
    touches.commit(7, 8);

    touches.commit(6, 8);
    let behind = touches.lost();
    touches.commit(7, 8);
    let an_old_quiesce_again = touches.lost();
    touches.commit(8, 9);

    assert_eq!(behind, Some(Whole::Unordered));
    assert_eq!(an_old_quiesce_again, Some(Whole::Unordered));
    assert_eq!(touches.lost(), None, "quiesce 8 walked after the loss");
}
