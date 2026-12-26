//! Git's lists read whole: every kind of row, and every way one can be cut.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use super::{Change, Kind, changes, contents, paths, publishable, sizes, submodules};
use crate::harness::publication::refusal::Refusal;

const OLD: &str = "5626abf0f72e58d7a153368ba57db4c673c0e171";
const NEW: &str = "f719efd430d52bcfc8566a43b2eb655688d38871";
const NONE: &str = "0000000000000000000000000000000000000000";

/// One row of a raw comparison.
fn row(modes: &str, objects: [&str; 2], status: &str, path: &str) -> Vec<u8> {
    format!(":{modes} {} {} {status}\0{path}\0", objects[0], objects[1]).into_bytes()
}

fn change(before: Kind, after: Kind, object: &str, path: &str) -> Change {
    Change {
        before,
        after,
        object: object.to_owned(),
        path: path.to_owned(),
    }
}

#[test]
fn a_comparison_reads_each_side_and_its_new_object() {
    let list = [
        row("100644 100644", [OLD, NEW], "M", "a b/tab\tname.txt"),
        row("000000 100755", [NONE, NEW], "A", "new.sh"),
        row("120000 000000", [OLD, NONE], "D", "link"),
        row("100644 160000", [OLD, NEW], "T", "née"),
        row("000000 000000", [NONE, NONE], "U", "conflict"),
    ]
    .concat();

    assert_eq!(
        changes(&list),
        Ok(vec![
            change(Kind::File, Kind::File, NEW, "a b/tab\tname.txt"),
            change(Kind::Absent, Kind::Executable, NEW, "new.sh"),
            change(Kind::Link, Kind::Absent, NONE, "link"),
            change(Kind::File, Kind::Submodule, NEW, "née"),
            change(Kind::Absent, Kind::Absent, NONE, "conflict"),
        ])
    );
    assert_eq!(changes(b""), Ok(Vec::new()));
}

// Value: protects=a list that lost a piece never publishes as a smaller one;
// seam=the same row cut in its path, before it, in its modes, and rows of
// another shape.
#[test]
fn a_cut_or_foreign_list_is_refused_whole() {
    let whole = row("100644 100644", [OLD, NEW], "M", "a.txt");
    for cut in [
        whole.get(..whole.len() - 1),
        whole.get(..whole.len() - 6),
        whole.get(..20),
        whole.get(1..),
    ] {
        let cut = cut.expect("a shorter row");
        assert_eq!(changes(cut), Err(Refusal::Incomplete), "{cut:?}");
    }
    for foreign in [
        &b":100600 100644 a b M\0a\0"[..],
        b":100644\0a\0",
        b"\xff\0a\0",
        b"\0",
    ] {
        assert_eq!(changes(foreign), Err(Refusal::Incomplete), "{foreign:?}");
    }
}

#[test]
fn a_name_that_is_not_text_is_refused_as_nearly_as_it_can_be_shown() {
    let mut list = row("000000 100644", [NONE, NEW], "A", "caf");
    list.truncate(list.len() - 1);
    list.extend_from_slice(b"\xe9.txt\0");

    let refused = changes(&list).expect_err("a name that is not UTF-8");

    assert_eq!(refused, Refusal::Name("caf\u{fffd}.txt".to_owned()));
    assert_eq!(
        refused.to_string(),
        "\"caf\u{fffd}.txt\" has a name that cannot be published: a name must be UTF-8 text without a backslash or a control character."
    );
}

#[test]
fn a_folder_list_yields_its_submodules_alone() {
    let list = format!("040000 tree {OLD}\tsrc\0160000 commit {NEW}\tsrc/lib\0");
    assert_eq!(
        submodules(list.as_bytes()),
        Ok(["src/lib".to_owned()].into())
    );
    assert_eq!(
        submodules(b"160000 commit\0"),
        Err(Refusal::Incomplete),
        "a row with no path was cut"
    );
}

#[test]
fn a_name_list_yields_every_name_or_none() {
    assert_eq!(
        paths(b"b\0a/c\0"),
        Ok(["a/c".to_owned(), "b".to_owned()].into())
    );
    assert_eq!(paths(b"b\0a/c"), Err(Refusal::Incomplete));
}

#[test]
fn contents_are_paired_with_the_objects_asked_for() {
    let answer = format!("{OLD} blob 5\na\nb\0c\n{NEW} blob 0\n\n");
    assert_eq!(
        contents(answer.as_bytes(), &[OLD, NEW]),
        Ok(vec![&b"a\nb\0c"[..], b""])
    );
    assert_eq!(contents(b"", &[]), Ok(Vec::new()));
}

// Value: a file's bytes are never another file's, or part of its own.
#[test]
fn contents_missing_misplaced_or_left_over_are_refused_whole() {
    let one = format!("{OLD} blob 3\nabc\n");
    for (answer, objects) in [
        (one.clone(), vec![NEW]),
        (one.clone(), vec![OLD, NEW]),
        (one, vec![]),
        (format!("{OLD} blob 4\nabc\n"), vec![OLD]),
        (format!("{OLD} blob 2\nabc\n"), vec![OLD]),
        (format!("{OLD} blob 9\nabc\n"), vec![OLD]),
        (format!("{OLD} blob x\nabc\n"), vec![OLD]),
        (format!("{OLD} missing\n"), vec![OLD]),
        (format!("{OLD} tree 3\nabc\n"), vec![OLD]),
    ] {
        assert_eq!(
            contents(answer.as_bytes(), &objects),
            Err(Refusal::Incomplete),
            "{answer:?}"
        );
    }
}

#[test]
fn sizes_are_paired_with_the_objects_asked_for_or_refused_whole() {
    let two = format!("{OLD} blob 5\n{NEW} blob 0\n");
    assert_eq!(sizes(two.as_bytes(), &[OLD, NEW]), Ok(vec![5, 0]));
    assert_eq!(sizes(b"", &[]), Ok(Vec::new()));
    let missing = format!("{OLD} missing\n");
    for (answer, objects) in [
        (two.as_bytes(), &[OLD][..]),
        (two.as_bytes(), &[NEW, OLD]),
        (two.as_bytes(), &[OLD, NEW, NEW]),
        (missing.as_bytes(), &[OLD]),
        (b"\xff\n", &[OLD]),
    ] {
        assert_eq!(sizes(answer, objects), Err(Refusal::Incomplete));
    }
}

#[test]
fn only_ordinary_files_on_both_sides_are_publishable() {
    let file = |path: &str| change(Kind::File, Kind::File, NEW, path);
    assert_eq!(
        publishable(&[file("a/b.txt"), file("a.b/c.txt"), file("a/c.txt")]),
        Ok(())
    );
    assert_eq!(
        publishable(&[file("a/b/c.txt"), file("a")]),
        Err(Refusal::FileAndFolder("a".to_owned()))
    );
}
