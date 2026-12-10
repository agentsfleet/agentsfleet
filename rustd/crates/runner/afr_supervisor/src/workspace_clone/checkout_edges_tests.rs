//! Edge tests for `workspace_clone::checkout::branch_tip` missing and symbolic refs.
#![expect(
    clippy::unwrap_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::fs;
use std::sync::atomic::AtomicBool;

use super::checkout::{CheckedOut, check_out};
use super::tests::{BASE, Fixture, NAME};

#[tokio::test]
async fn checkout_with_expected_head_refuses_missing_or_symbolic_origin_branch() {
    let fixture = Fixture::new();
    let ws1 = fixture.workspace("seed");
    fixture.check_out(&ws1, Some(BASE)).await.unwrap();

    let mirror = fixture.mirror();
    let bogus_oid = gix::ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
    let stop = AtomicBool::new(false);

    // Missing `origin/<base>` branch refuses at `checkout.rs:107`.
    let dest_missing = fixture.workspace("missing").join(NAME);
    assert!(
        check_out(
            &mirror,
            &dest_missing,
            "file:///unused",
            Some("no-such-branch"),
            Some(bogus_oid),
            &stop,
        )
        .is_err()
    );

    // Symbolic `refs/remotes/origin/sym` has no peeled id and refuses at `checkout.rs:112`.
    let sym_ref = mirror.join("refs/remotes/origin/sym");
    fs::create_dir_all(sym_ref.parent().unwrap()).unwrap();
    fs::write(&sym_ref, "ref: refs/remotes/origin/HEAD\n").unwrap();
    let dest_sym = fixture.workspace("sym").join(NAME);
    assert!(
        check_out(
            &mirror,
            &dest_sym,
            "file:///unused",
            Some("sym"),
            Some(bogus_oid),
            &stop,
        )
        .is_err()
    );

    // Non-matching `expected_head` returns `CheckedOut::Moved` without writing the worktree.
    let dest_moved = fixture.workspace("moved").join(NAME);
    let outcome = check_out(
        &mirror,
        &dest_moved,
        "file:///unused",
        Some(BASE),
        Some(bogus_oid),
        &stop,
    )
    .unwrap();
    assert!(matches!(outcome, CheckedOut::Moved));
}
