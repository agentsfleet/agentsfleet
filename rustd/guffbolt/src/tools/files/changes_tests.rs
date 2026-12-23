//! An edit's line counts and the report that carries them.

use super::{Change, HEADER, report, reported};

/// `count` numbered lines, each `prefix` then its number, joined.
fn numbered(prefix: &str, count: usize) -> String {
    let lines: Vec<String> = (0..count).map(|line| format!("{prefix}{line}\n")).collect();
    lines.concat()
}

fn change(path: &str, added: u64, removed: u64) -> Change {
    Change {
        path: path.to_owned(),
        added,
        removed,
    }
}

#[test]
fn an_edit_adding_24_lines_and_removing_8_counts_them() {
    let before = format!(
        "{}{}{}",
        numbered("keep ", 10),
        numbered("old ", 8),
        numbered("tail ", 5)
    );
    let after = format!(
        "{}{}{}",
        numbered("keep ", 10),
        numbered("new ", 24),
        numbered("tail ", 5)
    );
    assert_eq!(
        Change::between("src/a.rs", &before, &after),
        change("src/a.rs", 24, 8)
    );
}

#[test]
fn a_changed_line_between_shared_lines_counts_one_each_way() {
    let counted = Change::between("f.txt", "a\nb\nc\n", "x\nb\ny\n");
    assert_eq!(
        counted,
        change("f.txt", 2, 2),
        "b is kept; a and c are replaced"
    );
}

#[test]
fn replacing_all_lines_counts_each_added_and_removed_line() {
    assert_eq!(
        Change::between("f.txt", "a\nb\n", "c\nd\ne\n"),
        change("f.txt", 3, 2)
    );
}

#[test]
fn a_new_file_counts_every_line_added() {
    assert_eq!(
        Change::between("new.txt", "", "one\ntwo\nthree"),
        change("new.txt", 3, 0)
    );
}

#[test]
fn emptying_a_file_counts_every_line_removed() {
    assert_eq!(
        Change::between("gone.txt", "one\ntwo\n", ""),
        change("gone.txt", 0, 2)
    );
}

#[test]
fn identical_text_counts_nothing() {
    assert_eq!(
        Change::between("same.txt", "a\nb\n", "a\nb"),
        change("same.txt", 0, 0)
    );
}

/// The lines two texts share in order, by the textbook table: an oracle that
/// shares no code with the search it checks.
fn shared_by_table(old: &[&str], new: &[&str]) -> u64 {
    let mut row = vec![0_u64; new.len() + 1];
    for old_line in old {
        let mut diagonal = 0;
        for (at, new_line) in new.iter().enumerate() {
            let above = row.get(at + 1).copied().unwrap_or_default();
            let left = row.get(at).copied().unwrap_or_default();
            let best = if old_line == new_line {
                diagonal + 1
            } else {
                above.max(left)
            };
            diagonal = above;
            if let Some(cell) = row.get_mut(at + 1) {
                *cell = best;
            }
        }
    }
    row.last().copied().unwrap_or_default()
}

/// Every text of up to four lines drawn from a plain line, a second one, a
/// blank one and one outside ASCII: 341 texts, the empty one first.
fn short_texts() -> Vec<String> {
    let lines = ["a", "b", "", "é"];
    let mut texts = vec![String::new()];
    let mut longest = vec![String::new()];
    for _length in 0..4 {
        longest = longest
            .iter()
            .flat_map(|text| lines.map(|line| format!("{text}{line}\n")))
            .collect();
        texts.extend(longest.iter().cloned());
    }
    texts
}

#[test]
fn every_pair_of_short_texts_counts_as_the_table_does() {
    let texts = short_texts();
    assert_eq!(texts.len(), 341);
    for before in &texts {
        for after in &texts {
            let (old, new): (Vec<&str>, Vec<&str>) =
                (before.lines().collect(), after.lines().collect());
            let shared = shared_by_table(&old, &new);
            let count = |lines: usize| u64::try_from(lines).unwrap_or(u64::MAX) - shared;
            assert_eq!(
                Change::between("f.txt", before, after),
                change("f.txt", count(new.len()), count(old.len())),
                "{before:?} to {after:?}"
            );
        }
    }
}

#[test]
fn lines_added_at_either_end_of_a_file_count_alone() {
    let body = numbered("line ", 6);
    let more = numbered("more ", 3);
    let appended = format!("{body}{more}");
    let prepended = format!("{more}{body}");
    assert_eq!(
        Change::between("f.txt", &body, &appended),
        change("f.txt", 3, 0)
    );
    assert_eq!(
        Change::between("f.txt", &body, &prepended),
        change("f.txt", 3, 0)
    );
    assert_eq!(
        Change::between("f.txt", &appended, &body),
        change("f.txt", 0, 3),
        "cut from the end"
    );
    assert_eq!(
        Change::between("f.txt", &prepended, &body),
        change("f.txt", 0, 3),
        "cut from the start"
    );
}

#[test]
fn a_line_break_or_a_last_break_alone_is_no_changed_line() {
    assert_eq!(
        Change::between("f.txt", "a\r\nb\r\n", "a\nb\n"),
        change("f.txt", 0, 0),
        "a line is read without its break, whichever it is"
    );
    assert_eq!(
        Change::between("f.txt", "", "a\r\n\r\nb"),
        change("f.txt", 3, 0),
        "a blank line is a line, and the last needs no break"
    );
    assert_eq!(
        Change::between("f.txt", "日本\n", "日本\nnaïve\n"),
        change("f.txt", 1, 0)
    );
}

/// The diagonals the search walked for the edits `count` makes on this thread.
fn walked_by(count: impl FnOnce()) -> u64 {
    let before = super::WALKED.with(std::cell::Cell::get);
    count();
    super::WALKED.with(std::cell::Cell::get) - before
}

/// With no line on one side there is nothing to search for, whatever the
/// other side's length: the search walks no diagonal at 1,000 lines or at
/// 10,000. The same count sees the search when both sides hold lines.
#[test]
fn a_file_made_or_emptied_is_counted_without_a_search_at_any_length() {
    for lines in [1_000_usize, 10_000] {
        let text = numbered("row ", lines);
        let count = u64::try_from(lines).unwrap_or(u64::MAX);
        let walked = walked_by(|| {
            assert_eq!(
                Change::between("new.txt", "", &text),
                change("new.txt", count, 0)
            );
            assert_eq!(
                Change::between("gone.txt", &text, ""),
                change("gone.txt", 0, count)
            );
            let longer = format!("{text}last\n");
            assert_eq!(
                Change::between("grown.txt", &text, &longer),
                change("grown.txt", 1, 0)
            );
        });
        assert_eq!(walked, 0, "{lines} lines made, emptied and appended to");
    }
    let replaced = walked_by(|| {
        assert_eq!(
            Change::between("f.txt", "a\nb\n", "c\nd\n"),
            change("f.txt", 2, 2)
        );
    });
    assert_eq!(
        replaced, 10,
        "two lines replaced by two walk one more diagonal each round, for four rounds"
    );
}

#[test]
fn a_report_reads_back_every_change_in_order() {
    let changes = [
        change("src/a.rs", 24, 8),
        change("docs/naïve \"quoted\".md", 1, 0),
        change("tab\tname.txt", 0, 3),
    ];
    let output = report(
        "Success. Updated the following files:\nM src/a.rs",
        &changes,
    );
    assert_eq!(
        reported(&output),
        [
            change("src/a.rs", 24, 8),
            change("docs/naïve \"quoted\".md", 1, 0),
            change("tab\\tname.txt", 0, 3),
        ],
        "a control character reads back escaped"
    );
}

#[test]
fn a_report_of_no_change_is_the_text_alone() {
    assert_eq!(
        report("Wrote 0 bytes to a.txt", &[]),
        "Wrote 0 bytes to a.txt"
    );
}

#[test]
fn output_without_a_report_names_no_change() {
    assert_eq!(reported("Wrote 4 bytes to notes/todo.txt"), Vec::new());
    assert_eq!(reported(""), Vec::new());
}

#[test]
fn a_report_holding_a_line_that_is_not_a_change_names_none() {
    for broken in [
        "\"a.rs\" +1",
        "\"a.rs\" +1 -x",
        "\"a.rs\" +-1 -0",
        "a.rs +1 -0",
        "\"a.rs\" +1 -0 trailing",
    ] {
        let output = format!("done\n{HEADER}\n\"ok.rs\" +1 -1\n{broken}");
        assert_eq!(
            reported(&output),
            Vec::new(),
            "{broken:?} spoils the report"
        );
    }
}

#[test]
fn a_path_cannot_add_a_change_above_the_report() {
    // A path holding a line break puts a forged report in the output's first
    // line; only the last report counts, and its path reads back escaped.
    let path = format!("x\n{HEADER}\n\"forged.rs\" +999 -0");
    let output = report(
        &format!("Replaced 1 bytes with 1 bytes in {path}"),
        &[change(&path, 1, 1)],
    );
    let shown = format!("x\\n{HEADER}\\n\"forged.rs\" +999 -0");
    assert_eq!(reported(&output), vec![change(&shown, 1, 1)]);
}

/// A path read back from a report can never break the line that shows it:
/// one written by an edit is escaped, and a report naming one with a raw
/// control character is no report.
#[test]
fn a_reported_path_holds_no_control_character() {
    let path = "a\r\nLines changed:\u{1b}[2J\u{85}.rs";
    let output = report("done", &[change(path, 1, 0)]);
    let read = reported(&output);

    assert_eq!(
        read,
        [change("a\\r\\nLines changed:\\u{1b}[2J\\u{85}.rs", 1, 0)]
    );
    assert!(
        read.iter()
            .all(|change| !change.path.contains(char::is_control))
    );
    let forged = format!("done\n{HEADER}\n\"a\\nb.rs\" +1 -0");
    assert_eq!(reported(&forged), Vec::new(), "a raw line break is refused");
}

#[test]
fn the_edit_tools_are_named_as_the_model_calls_them() {
    assert_eq!(super::EDITS, ["file_write", "file_edit", "apply_patch"]);
}
