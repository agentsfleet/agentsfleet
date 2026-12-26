//! What a checkout publishes, read from real Git repositories through the real
//! guest agent.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::durable_task::DurableTaskFileChange;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use guffbolt::ToolOutput;
use tokio_util::sync::CancellationToken;

use super::{CHANGES, Candidate, FOLDERS, candidate};
use crate::fixture::Checkout;
use crate::fixture::checkout::REPOSITORY;

mod hostile;
mod refusals;

/// Reads `checkout` against its pull request's tree.
async fn read(checkout: &Checkout) -> Result<Candidate, ToolOutput> {
    let stop = CancellationToken::new();
    candidate(&checkout.agent, REPOSITORY, &checkout.base, &stop).await
}

/// [`read`] for a checkout that can be published.
async fn published(checkout: &Checkout) -> Candidate {
    read(checkout)
        .await
        .unwrap_or_else(|refused| panic!("the checkout was refused: {}", refused.text))
}

/// Each change's path, and its contents when it stays.
fn files(candidate: &Candidate) -> Vec<(&str, Option<Vec<u8>>)> {
    let contents = |change: &DurableTaskFileChange| {
        let encoded = change.contents.as_deref()?;
        Some(BASE64_STANDARD.decode(encoded).expect("standard base64"))
    };
    candidate
        .changes
        .iter()
        .map(|change| (change.path.as_str(), contents(change)))
        .collect()
}

// Value: protects=an edit publishes as itself and nothing else moves;
// fails_when=a file the fleet left alone enters the change, or the scratch
// folder stays in the workspace; seam=the sandbox's own Git over a checkout.
#[tokio::test]
async fn an_edit_publishes_alone_and_leaves_every_other_entry_as_it_was() {
    let checkout = Checkout::start().await;
    checkout.write("ordinary.txt", b"after\n");

    let read = published(&checkout).await;

    assert_eq!(files(&read), [("ordinary.txt", Some(b"after\n".to_vec()))]);
    checkout.git(&["add", "ordinary.txt"]);
    assert_eq!(read.tested_tree, checkout.git(&["write-tree"]));
    assert_eq!(checkout.beside(), [""; 0], "the scratch folder is gone");
}

#[tokio::test]
async fn a_checkout_nobody_changed_makes_the_same_tree_and_no_change() {
    let checkout = Checkout::start().await;

    let read = published(&checkout).await;

    assert_eq!(read.tested_tree, checkout.base);
    assert_eq!(files(&read), []);
}

// Value: protects=a task publishes as often as its work needs, each time only
// what changed since; fails_when=the tree a publication made is not kept in the
// checkout, so the next one has nothing to compare with; seam=two readings of
// one checkout, with nothing staged or committed between them.
#[tokio::test]
async fn a_second_reading_against_the_first_tree_lists_only_the_second_change() {
    let mut checkout = Checkout::start().await;
    checkout.write("folder/first.txt", b"first change\n");
    let first = published(&checkout).await;
    checkout.base.clone_from(&first.tested_tree);
    checkout.write("second.txt", b"second change\n");

    let second = published(&checkout).await;

    assert_eq!(
        files(&second),
        [("second.txt", Some(b"second change\n".to_vec()))]
    );
}

// Value: protects=a large repair publishes whole; fails_when=a count of files,
// a folder depth or a size of our own refuses it; seam=one reading of 34 files,
// one forty folders deep and one of 5 MiB, against the tree plain Git makes.
#[tokio::test]
async fn many_deep_and_large_files_publish_with_no_limit_of_ours() {
    let checkout = Checkout::start().await;
    for number in 0..33 {
        checkout.write(&format!("many/{number:02}.txt"), b"one of many\n");
    }
    let deep = format!("{}/leaf.txt", vec!["d"; 40].join("/"));
    checkout.write(&deep, b"deep\n");
    let large: Vec<u8> = (0..5 * 1024 * 1024_u32)
        .map(|at| at.to_le_bytes()[1])
        .collect();
    checkout.write("large.bin", &large);

    let read = published(&checkout).await;

    let files = files(&read);
    assert_eq!(files.len(), 35);
    assert!(files.contains(&(deep.as_str(), Some(b"deep\n".to_vec()))));
    assert!(files.contains(&("large.bin", Some(large))));
    checkout.git(&["add", "--all"]);
    assert_eq!(read.tested_tree, checkout.git(&["write-tree"]));
}

#[tokio::test]
async fn a_workflow_and_a_deletion_publish_like_any_other_file() {
    let mut checkout = Checkout::start().await;
    checkout.write("gone.txt", b"soon\n");
    checkout.git(&["add", "gone.txt"]);
    checkout.rebase();
    std::fs::remove_file(checkout.root.join("gone.txt")).expect("the deletion");
    checkout.write(".github/workflows/check.yml", b"on: push\n");

    let read = published(&checkout).await;

    assert_eq!(
        files(&read),
        [
            (".github/workflows/check.yml", Some(b"on: push\n".to_vec())),
            ("gone.txt", None),
        ]
    );
}

// Value: protects=a deletion of every file still publishes; seam=a change with
// no contents to read.
#[tokio::test]
async fn an_empty_file_and_a_deletion_alone_carry_no_bytes() {
    let mut checkout = Checkout::start().await;
    checkout.write("empty.txt", b"");
    assert_eq!(
        files(&published(&checkout).await),
        [("empty.txt", Some(Vec::new()))]
    );
    checkout.git(&["add", "empty.txt"]);
    checkout.rebase();
    std::fs::remove_file(checkout.root.join("empty.txt")).expect("the deletion");
    assert_eq!(files(&published(&checkout).await), [("empty.txt", None)]);
}

// Value: protects=the repository's own line-end rules decide what an edited
// file holds, and a file nobody touched is never rewritten by them;
// fails_when=a checkout with CRLF line ends publishes every file, or a stored
// CRLF file is converted beside an unrelated edit; seam=attributes in the
// checkout, read for the paths whose bytes changed.
#[tokio::test]
async fn line_end_rules_convert_an_edited_file_and_leave_the_others_alone() {
    let mut checkout = Checkout::start().await;
    checkout.write("stored.txt", b"kept\r\n");
    checkout.write("windows.txt", b"one\n");
    checkout.git(&["add", "--all", "--", "stored.txt", "windows.txt"]);
    checkout.write(".gitattributes", b"* text\nwindows.txt eol=crlf\n");
    checkout.git(&["add", ".gitattributes"]);
    checkout.rebase();
    checkout.write("windows.txt", b"one\r\n");
    checkout.write("ordinary.txt", b"after\n");

    assert_eq!(
        files(&published(&checkout).await),
        [("ordinary.txt", Some(b"after\n".to_vec()))],
        "neither the CRLF checkout nor the stored CRLF file is a change"
    );

    checkout.write("windows.txt", b"one\r\ntwo\r\n");
    checkout.write("stored.txt", b"edited\r\n");

    assert_eq!(
        files(&published(&checkout).await),
        [
            ("ordinary.txt", Some(b"after\n".to_vec())),
            ("stored.txt", Some(b"edited\n".to_vec())),
            ("windows.txt", Some(b"one\ntwo\n".to_vec())),
        ]
    );
}

// Value: protects=a repository whose checkout holds CRLF line ends still
// publishes; fails_when=an executable or the submodule settings nobody touched
// are refused for the line ends the repository's own rules gave them, or a real
// edit of one is not; seam=the comparison without those rules, then with them.
#[tokio::test]
async fn an_untouched_executable_with_checkout_line_ends_refuses_nothing() {
    let mut checkout = Checkout::start().await;
    checkout.write(".gitmodules", b"[submodule]\n");
    checkout.write(".gitattributes", b"* text eol=crlf\n");
    checkout.git(&["add", ".gitmodules", ".gitattributes"]);
    checkout.rebase();
    checkout.write(".gitmodules", b"[submodule]\r\n");
    checkout.write("script.sh", b"#!/bin/sh\r\nexit 0\r\n");
    checkout.write("ordinary.txt", b"after\r\n");

    assert_eq!(
        files(&published(&checkout).await),
        [("ordinary.txt", Some(b"after\n".to_vec()))]
    );

    checkout.write("script.sh", b"#!/bin/sh\r\nexit 1\r\n");
    assert_eq!(
        read(&checkout).await.expect_err("refused").text,
        "[agentsfleetd_refused] The change could not be published: \"script.sh\" is an executable file, and only files without the executable bit can be added, changed or deleted."
    );
}

// Value: protects=a file the fleet added on purpose is published although
// ignored; fails_when=it is left out without a word, or an ignored file nobody
// staged is published; seam=the fleet's own index and both ignore lists.
#[tokio::test]
async fn an_ignored_file_publishes_only_once_it_is_staged() {
    let mut checkout = Checkout::start().await;
    checkout.write(".gitignore", b"*.log\n");
    checkout.git(&["add", ".gitignore"]);
    checkout.rebase();
    checkout.write(".git/info/exclude", b"*.local\n");
    checkout.write("kept.log", b"asked for\n");
    checkout.write("noise.log", b"not asked for\n");
    checkout.write("notes.local", b"private\n");
    checkout.git(&["add", "--force", "kept.log"]);
    checkout.write("kept.log", b"edited since\n");

    assert_eq!(
        files(&published(&checkout).await),
        [("kept.log", Some(b"edited since\n".to_vec()))]
    );

    std::fs::remove_file(checkout.root.join("kept.log")).expect("the removal");
    assert_eq!(files(&published(&checkout).await), []);
}

#[tokio::test]
async fn a_file_staged_for_deletion_but_still_there_is_no_change() {
    let checkout = Checkout::start().await;
    checkout.git(&["rm", "--quiet", "--cached", "ordinary.txt"]);

    assert_eq!(files(&published(&checkout).await), []);

    std::fs::remove_file(checkout.root.join("ordinary.txt")).expect("the deletion");
    assert_eq!(files(&published(&checkout).await), [("ordinary.txt", None)]);
}

// Value: a list too long to read is told as what it means for the fleet: a
// change no message carries, or a repository too wide to search.
#[test]
fn a_list_past_its_bound_says_what_is_too_large() {
    assert_eq!(
        (CHANGES.past)(400 * 1024 * 1024).to_string(),
        "the change is 100 MiB once encoded, and one publication carries at most 32 MiB."
    );
    assert_eq!(
        (FOLDERS.past)(CHANGES.bytes + 1).to_string(),
        "the repository has too many folders to search them all for submodules."
    );
}
