//! What a save's walk says of how it read the workspace.

use af_core::test_util::trace::Capture;
use af_guest_wire::tree::{QuiesceWalk, Whole};

use super::said;

#[test]
fn a_walk_says_whether_it_read_what_was_touched_or_every_entry_and_why() {
    let capture = Capture::install();
    let walked = |whole| QuiesceWalk {
        quiesce: 0,
        delta: true,
        roots: Vec::new(),
        removed: Vec::new(),
        entries: 3,
        changed_bytes: 9,
        whole,
    };

    said(&walked(None));
    said(&walked(Some(Whole::Overflowed)));

    let tracked = capture.only("agent_quiesce_tracked");
    let whole = capture.only("agent_quiesce_walked_whole");
    assert_eq!(tracked.field("entries"), Some("3"));
    assert_eq!(tracked.field("reason"), None);
    assert_eq!(whole.field("reason"), Some("overflowed"));
    assert_eq!(whole.field("changed_bytes"), Some("9"));
}
