//! What a publication cannot carry, each refusal naming its file in one
//! sentence, and nothing left behind in the workspace.

use std::fs;
use std::os::unix::fs::symlink;

use tokio_util::sync::CancellationToken;

use super::{Checkout, candidate, read};
use crate::fixture::checkout::{REPOSITORY, SUBMODULE_COMMIT};
use crate::fixture::losing::{Losing, Lost};

/// Reads `checkout` and answers why it was refused, without what every refusal
/// starts with.
async fn refusal(checkout: &Checkout) -> String {
    let refused = read(checkout).await.expect_err("a refusal").text;
    assert_eq!(checkout.beside(), [""; 0], "the scratch folder is gone");
    refused
        .strip_prefix("[agentsfleetd_refused] The change could not be published: ")
        .unwrap_or_else(|| panic!("not a refusal of the change: {refused}"))
        .to_owned()
}

/// An edit's name, and how it is made.
type Edit = (&'static str, fn(&Checkout));

/// Asserts that every one of `edits`, each made in a checkout of its own, is
/// refused as `expected`.
async fn each_refused(edits: &[Edit], expected: &str) {
    for (edit, make) in edits {
        let checkout = Checkout::start().await;
        checkout.write("ordinary.txt", b"after\n");
        make(&checkout);
        assert_eq!(refusal(&checkout).await, expected, "{edit}");
    }
}

/// The identifier of a blob the checkout holds.
fn blob(checkout: &Checkout) -> String {
    checkout.git(&["rev-parse", &format!("{}:ordinary.txt", checkout.base)])
}

fn stage(checkout: &Checkout, mode: &str, object: &str, path: &str) {
    let entry = format!("{mode},{object},{path}");
    checkout.git(&["update-index", "--add", "--cacheinfo", &entry]);
}

// Value: protects=a submodule never moves, vanishes or hides files behind its
// own index; fails_when=one of the ways to change it publishes, or is left out
// without a word; seam=the base tree, the staged index and the folder itself.
#[tokio::test]
async fn a_submodule_changed_in_any_way_is_refused_by_name() {
    each_refused(
        &[
            ("staged at another commit", |checkout| {
                stage(checkout, "160000", &"2".repeat(40), "module");
            }),
            ("staged for deletion", |checkout| {
                checkout.git(&["update-index", "--force-remove", "module"]);
            }),
            ("staged as a file", |checkout| {
                stage(checkout, "100644", &blob(checkout), "module");
            }),
            ("staged as a folder", |checkout| {
                checkout.git(&["update-index", "--force-remove", "module"]);
                stage(checkout, "100644", &blob(checkout), "module/child");
            }),
            ("its folder removed", |checkout| {
                fs::remove_dir(checkout.root.join("module")).expect("the folder goes");
            }),
            ("its folder a link", |checkout| {
                fs::remove_dir(checkout.root.join("module")).expect("the folder goes");
                symlink(".", checkout.root.join("module")).expect("the link");
            }),
            ("its folder a file", |checkout| {
                fs::remove_dir(checkout.root.join("module")).expect("the folder goes");
                checkout.write("module", b"replacement");
            }),
            ("filled, and hidden from the index", |checkout| {
                checkout.write("module/hidden.txt", b"changed");
                checkout.git(&["update-index", "--assume-unchanged", "module"]);
            }),
        ],
        "\"module\" is a submodule, and a submodule cannot be changed, removed or filled with files in a publication.",
    )
    .await;
}

// Value: protects=a fleet whose sandbox went away is told that, and never that
// it changed a submodule; fails_when=a listing that got no answer reads as a
// folder that is not empty; seam=a real checkout whose folder listing is lost.
#[tokio::test]
async fn a_submodule_nobody_could_look_at_is_not_a_changed_one() {
    let checkout = Checkout::start().await;
    checkout.write("ordinary.txt", b"after\n");
    let agent = Losing {
        agent: &checkout.agent,
        lost: Lost::Listing,
    };
    let stop = CancellationToken::new();

    let read = candidate(&agent, REPOSITORY, &checkout.base, &stop).await;

    assert_eq!(
        read.expect_err("no answer").text,
        "[sandbox_unavailable] The task's workspace did not answer, so nothing was published."
    );
    assert_eq!(checkout.beside(), [""; 0], "the scratch folder is gone");
}

// Value: a merge that stopped on a submodule is not a submodule left alone.
#[tokio::test]
async fn a_submodule_in_conflict_is_refused_by_name() {
    let checkout = Checkout::start().await;
    let commits = [SUBMODULE_COMMIT.to_owned(), "2".repeat(40), "3".repeat(40)];
    let [base, ours, theirs] = commits;
    let rows =
        format!("160000 {base} 1\tmodule\n160000 {ours} 2\tmodule\n160000 {theirs} 3\tmodule\n");
    fs::write(checkout.outside("rows"), rows).expect("the conflict");
    checkout.git(&["update-index", "--force-remove", "module"]);
    let staged = std::process::Command::new("git")
        .args(["update-index", "--index-info"])
        .current_dir(&checkout.root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .stdin(fs::File::open(checkout.outside("rows")).expect("the conflict"))
        .status()
        .expect("git runs");
    assert!(staged.success());

    assert_eq!(
        refusal(&checkout).await,
        "\"module\" is a submodule, and a submodule cannot be changed, removed or filled with files in a publication."
    );
}

#[tokio::test]
async fn a_repository_nested_in_the_checkout_is_refused_as_the_submodule_it_would_become() {
    let checkout = Checkout::start().await;
    checkout.write("nested/file.txt", b"theirs\n");
    checkout.git(&["init", "--quiet", "nested"]);

    assert_eq!(
        refusal(&checkout).await,
        "Git could not read the workspace: 'nested/' does not have a commit checked out."
    );

    checkout.git(&[
        "-C",
        "nested",
        "commit",
        "--quiet",
        "--allow-empty",
        "--message",
        "x",
    ]);
    assert_eq!(
        refusal(&checkout).await,
        "\"nested\" is a submodule, and a submodule cannot be changed, removed or filled with files in a publication."
    );
}

#[tokio::test]
async fn a_link_added_changed_or_deleted_is_refused_by_name() {
    each_refused(
        &[
            ("changed", |checkout| {
                fs::remove_file(checkout.root.join("link")).expect("the link goes");
                symlink("script.sh", checkout.root.join("link")).expect("the link");
            }),
            ("deleted", |checkout| {
                fs::remove_file(checkout.root.join("link")).expect("the link goes");
            }),
            ("replaced by a file", |checkout| {
                fs::remove_file(checkout.root.join("link")).expect("the link goes");
                checkout.write("link", b"a file now\n");
            }),
        ],
        "\"link\" is a symbolic link, and only ordinary files can be added, changed or deleted.",
    )
    .await;
}

#[tokio::test]
async fn an_executable_changed_deleted_or_made_is_refused_by_name() {
    each_refused(
        &[
            ("changed", |checkout| {
                checkout.write("script.sh", b"#!/bin/sh\nexit 1\n");
            }),
            ("deleted", |checkout| {
                fs::remove_file(checkout.root.join("script.sh")).expect("the script goes");
            }),
        ],
        "\"script.sh\" is an executable file, and only files without the executable bit can be added, changed or deleted.",
    )
    .await;
    each_refused(
        &[("made executable", |checkout| {
            checkout.executable("ordinary.txt");
        })],
        "\"ordinary.txt\" is an executable file, and only files without the executable bit can be added, changed or deleted.",
    )
    .await;
}

#[tokio::test]
async fn submodule_settings_are_refused_in_any_case_and_folder() {
    for path in [".gitmodules", "nested/.GitModules"] {
        let checkout = Checkout::start().await;
        checkout.write(path, b"[submodule \"x\"]\n");
        assert_eq!(
            refusal(&checkout).await,
            format!(
                "{path:?} sets up submodules, and it cannot be added, changed or deleted in a publication."
            )
        );
    }
}

#[tokio::test]
async fn a_name_github_cannot_take_is_refused_in_readable_form() {
    for (name, shown) in [
        ("back\\slash.txt", r#""back\\slash.txt""#),
        ("two\nlines.txt", r#""two\nlines.txt""#),
    ] {
        let checkout = Checkout::start().await;
        checkout.write(name, b"x\n");
        assert_eq!(
            refusal(&checkout).await,
            format!(
                "{shown} has a name that cannot be published: a name must be UTF-8 text without a backslash or a control character."
            )
        );
    }
}

#[tokio::test]
async fn a_file_that_became_a_folder_is_refused_as_two_publications() {
    let checkout = Checkout::start().await;
    fs::remove_file(checkout.root.join("ordinary.txt")).expect("the file goes");
    checkout.write("ordinary.txt/deep/inside.txt", b"x\n");

    assert_eq!(
        refusal(&checkout).await,
        "\"ordinary.txt\" is a file on one side of the change and a folder on the other; publish its removal first, then what replaces it."
    );
}

// Value: protects=a sparse checkout never publishes the deletion of every file
// it leaves out; fails_when=a missing file its index hides counts as deleted;
// seam=the index flag a sparse checkout sets.
#[tokio::test]
async fn a_file_a_sparse_checkout_left_out_is_not_a_deletion() {
    let checkout = Checkout::start().await;
    for left_out in ["ordinary.txt", "script.sh", "link"] {
        checkout.git(&["update-index", "--skip-worktree", left_out]);
        fs::remove_file(checkout.root.join(left_out)).expect("the file is left out");
    }

    assert_eq!(
        refusal(&checkout).await,
        "\"link\" is in the repository but was left out of this checkout, so publishing would delete it; run `git sparse-checkout disable`, or restore the file."
    );
}

// Value: protects=a change past what one message carries says so before the
// runner reads it; seam=a 25 MiB file, a third longer once encoded.
#[tokio::test]
async fn a_change_no_message_carries_is_refused_with_its_size() {
    let checkout = Checkout::start().await;
    let large = fs::File::create(checkout.root.join("large.bin")).expect("the file");
    large.set_len(25 * 1024 * 1024).expect("its length");

    assert_eq!(
        refusal(&checkout).await,
        "the change is 34 MiB once encoded, and one publication carries at most 32 MiB; its largest file is \"large.bin\", 25 MiB."
    );
}

#[tokio::test]
async fn a_tree_the_checkout_does_not_hold_is_refused_in_gits_words() {
    let mut checkout = Checkout::start().await;
    checkout.base = "4".repeat(40);

    assert_eq!(
        refusal(&checkout).await,
        "Git could not read the workspace: not a tree object."
    );
}
