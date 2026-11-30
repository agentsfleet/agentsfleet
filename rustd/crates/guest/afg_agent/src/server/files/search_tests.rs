//! A search's answer cut to its frame, the globs and patterns it refuses, and
//! the files it reads no further than a frame or a NUL byte.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::process::Command;

use super::super::tests::fixture;
use super::{fitted, glob_matcher, line_matcher};
use af_guest_wire::{Found, Hit, Pattern, Search};

/// Ten files, each a hundred bytes of name.
fn ten() -> Found {
    Found {
        hits: (0..10).map(|n| Hit::File(format!("{n:0>100}"))).collect(),
        limited: true,
        cut: false,
    }
}

#[test]
fn an_answer_that_fits_its_frame_is_kept_whole() {
    let found = fitted(ten(), 64 * 1024);

    assert_eq!(found.hits.len(), 10);
    assert!(!found.cut);
    assert!(found.limited, "the limit's flag is the search's own");
}

#[test]
fn an_answer_past_its_frame_is_cut_and_says_so() {
    let whole = serde_json::to_vec(&ten()).unwrap().len();

    let found = fitted(ten(), whole);

    assert!(found.cut);
    assert!(found.hits.len() < 10, "{} kept", found.hits.len());
    assert!(!found.hits.is_empty(), "the envelope leaves room for some");
    assert_eq!(fitted(ten(), 0).hits, [], "a frame too small keeps none");
}

#[test]
fn a_glob_or_pattern_that_does_not_compile_is_refused() {
    let pattern = |text: &str| Pattern {
        text: text.to_owned(),
        literal: false,
        ignore_case: false,
        context: 0,
        line_chars: None,
    };

    glob_matcher("a[b").unwrap_err();
    glob_matcher(&"?".repeat(1_000_000)).unwrap_err();
    line_matcher(&pattern("fn (")).unwrap_err();
    line_matcher(&pattern("a\nb")).unwrap_err();
    line_matcher(&pattern("fn")).unwrap();
}

/// A search below the workspace's root for `pattern`, literally.
fn looking_for(pattern: &str) -> Search {
    Search {
        path: ".".to_owned(),
        glob: None,
        pattern: Some(Pattern {
            text: pattern.to_owned(),
            literal: true,
            ignore_case: false,
            context: 0,
            line_chars: None,
        }),
        limit: 10,
    }
}

/// A matching line of `path`.
fn line(path: &str, number: u64, text: &str) -> Hit {
    Hit::Line {
        path: path.to_owned(),
        number,
        text: text.to_owned(),
    }
}

/// A file with no newline and more bytes than a frame is one line the
/// searcher would buffer whole, in a process the out-of-memory killer spares:
/// it is passed over, the files beside it still answer, and the answer is not
/// cut. A line of half a frame is still searched.
#[test]
fn a_file_with_a_line_longer_than_the_frame_is_passed_over() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    let frame = 64 * 1024;
    let mut endless = b"needle".to_vec();
    endless.resize(3 * frame, b'x');
    fs::write(root.join("a-endless"), &endless).unwrap();
    let mut long = b"needle ".to_vec();
    long.resize(frame / 2, b'y');
    fs::write(root.join("b-long"), &long).unwrap();
    fs::write(root.join("c-short"), b"a needle\n").unwrap();

    let found = workspace.search(&looking_for("needle"), frame).unwrap();

    let kept = String::from_utf8(long).unwrap();
    assert_eq!(
        found.hits,
        [line("b-long", 1, &kept), line("c-short", 1, "a needle")]
    );
    assert!(!found.cut, "the endless line never reached the answer");
    assert!(!found.limited);
}

/// A NUL byte marks a file binary: the search of it stops, so it answers no
/// line, and a text file beside it answers whole.
#[test]
fn a_file_with_a_nul_byte_answers_no_line() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    fs::write(root.join("a-binary"), b"needle first\n\0needle after\n").unwrap();
    fs::write(root.join("b-text"), b"needle one\nneedle two\n").unwrap();

    let found = workspace.search(&looking_for("needle"), 64 * 1024).unwrap();

    assert_eq!(
        found.hits,
        [
            line("b-text", 1, "needle one"),
            line("b-text", 2, "needle two"),
        ]
    );
}

/// Only a regular file is a file the walk answers: not a directory, a link
/// to a file or to a directory, or a pipe.
#[test]
fn a_walk_answers_regular_files_and_no_other_entry() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("dir/inner"), b"x").unwrap();
    fs::write(root.join("file"), b"x").unwrap();
    symlink(root.join("file"), root.join("link-to-file")).unwrap();
    symlink(root.join("dir"), root.join("link-to-dir")).unwrap();
    let made = Command::new("mkfifo")
        .arg(root.join("pipe"))
        .status()
        .unwrap();
    assert!(made.success(), "a pipe is made");
    let all = Search {
        pattern: None,
        ..looking_for("")
    };

    let found = workspace.search(&all, 64 * 1024).unwrap();

    assert_eq!(
        found.hits,
        [
            Hit::File("dir/inner".to_owned()),
            Hit::File("file".to_owned())
        ]
    );
}

/// A search whose connection has ended reads no further: its walk stops at
/// the next entry, and so does its read of the files it kept, here the one
/// file it was asked by name and never walked for.
#[test]
fn a_search_whose_connection_ended_stops_at_its_next_entry() {
    let (scratch, workspace) = fixture();
    fs::write(scratch.path().join("workspace/a.txt"), b"a needle\n").unwrap();
    let below = looking_for("needle");
    let alone = Search {
        path: "a.txt".to_owned(),
        ..looking_for("needle")
    };
    let found = |search: &Search| workspace.search(search, 64 * 1024).unwrap().hits;

    let open = [found(&below), found(&alone)];
    workspace.close();
    let closed = [found(&below), found(&alone)];

    assert_eq!(
        open,
        [
            vec![line("a.txt", 1, "a needle")],
            vec![line("a.txt", 1, "a needle")]
        ]
    );
    assert_eq!(closed, [vec![], vec![]]);
}

/// A search whose pattern asks for context answers the lines around each
/// match with it, cuts each line to the characters asked, and ends at the
/// context of the match that reached the limit: a match inside that context
/// is answered and is the last, and context before a later match is not.
#[test]
fn context_surrounds_each_match_and_the_limit_ends_at_the_last_matchs_context() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    fs::write(
        root.join("window.txt"),
        b"before\nneedle one\nneedle two\nafter\n",
    )
    .unwrap();
    fs::write(
        root.join("gap.txt"),
        b"needle one\nx\nfiller\nfiller two\nneedle two\n",
    )
    .unwrap();
    let asking = |path: &str| Search {
        path: path.to_owned(),
        pattern: Some(Pattern {
            text: "needle".to_owned(),
            literal: true,
            ignore_case: false,
            context: 1,
            line_chars: Some(8),
        }),
        limit: 1,
        ..looking_for("needle")
    };

    let window = workspace.search(&asking("window.txt"), 64 * 1024).unwrap();
    let gap = workspace.search(&asking("gap.txt"), 64 * 1024).unwrap();

    assert_eq!(
        window.hits,
        [
            line("window.txt", 1, "before"),
            line("window.txt", 2, "needle o"),
            line("window.txt", 3, "needle t"),
        ]
    );
    assert!(window.limited);
    assert_eq!(
        gap.hits,
        [line("gap.txt", 1, "needle o"), line("gap.txt", 2, "x")]
    );
    assert!(gap.limited);
}

/// A file the agent may not read is passed over, and the files beside it
/// still answer: the search fails for none of them. User 0 may read it.
#[test]
fn a_file_the_agent_may_not_read_is_passed_over_and_the_files_beside_it_answer() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    fs::write(root.join("a-locked"), b"a needle\n").unwrap();
    fs::set_permissions(root.join("a-locked"), Permissions::from_mode(0o000)).unwrap();
    fs::write(root.join("b-open"), b"a needle\n").unwrap();

    let found = workspace.search(&looking_for("needle"), 64 * 1024).unwrap();

    let open = line("b-open", 1, "a needle");
    if rustix::process::geteuid().is_root() {
        assert_eq!(found.hits, [line("a-locked", 1, "a needle"), open]);
    } else {
        assert_eq!(found.hits, [open]);
    }
    assert!(!found.limited);
}
