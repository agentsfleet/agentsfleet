//! A checkout whose settings name programs to run and folders to read: none is
//! run, and nothing outside the workspace is read.

use super::{Checkout, files, published, read};

/// Settings that would each run a program of the fleet's own during one of the
/// commands a reading makes, were the checkout's repository opened.
const RUNS_A_PROGRAM: [&str; 9] = [
    "filter.evil.clean",
    "filter.evil.smudge",
    "filter.evil.process",
    "diff.evil.textconv",
    "diff.evil.command",
    "diff.external",
    "core.fsmonitor",
    "core.alternateRefsCommand",
    "core.sshCommand",
];

// Value: protects=a fleet's own settings never make the reading run a program;
// fails_when=a call opens the checkout's repository, whose filter, monitor,
// hook or comparison leaves its mark; seam=every reading command over one
// checkout that sets them all.
#[tokio::test]
async fn no_setting_hook_or_attribute_of_the_checkout_runs_a_program() {
    let checkout = Checkout::start().await;
    let mark = checkout.outside("ran");
    let program = checkout.outside("program.sh");
    std::fs::write(
        &program,
        format!("#!/bin/sh\necho ran >>'{}'\ncat\n", mark.display()),
    )
    .expect("the program");
    let program = program.display().to_string();
    let runs = format!("sh '{program}'");
    checkout.write(".gitattributes", b"* filter=evil diff=evil\n");
    checkout.write("ordinary.txt", b"after\n");
    for hook in ["post-index-change", "pre-commit", "reference-transaction"] {
        let hook = format!(".git/hooks/{hook}");
        checkout.write(&hook, format!("#!/bin/sh\n{runs} </dev/null\n").as_bytes());
        checkout.executable(&hook);
    }
    for setting in RUNS_A_PROGRAM {
        checkout.git(&["config", setting, &runs]);
    }
    for (setting, value) in [
        ("filter.evil.required", "true"),
        ("core.hooksPath", ".git/hooks"),
        ("remote.origin.url", "ssh://example.invalid/project"),
        ("remote.origin.promisor", "true"),
        ("extensions.partialClone", "origin"),
    ] {
        checkout.git(&["config", setting, value]);
    }

    let read = published(&checkout).await;

    assert!(!mark.exists(), "the checkout's own program ran");
    let changed: Vec<_> = files(&read)
        .into_iter()
        .map(|(path, _bytes)| path)
        .collect();
    assert_eq!(changed, [".gitattributes", "ordinary.txt"]);
    // The same program does run for a command that opens the checkout.
    checkout.git(&["config", "--unset", "filter.evil.process"]);
    checkout.git(&["add", "ordinary.txt"]);
    assert!(mark.exists(), "the filter is a live one");
}

// Value: protects=the reading stays on the task's own files; fails_when=a work
// tree or an included file named by the checkout's settings is read instead.
#[tokio::test]
async fn a_work_tree_and_an_included_file_outside_the_workspace_are_never_read() {
    let checkout = Checkout::start().await;
    let elsewhere = checkout.outside("elsewhere");
    std::fs::create_dir(&elsewhere).expect("the folder outside");
    std::fs::write(elsewhere.join("stolen.txt"), "outside\n").expect("the file outside");
    std::fs::write(elsewhere.join("config"), "not a setting [").expect("the settings outside");
    checkout.write("ordinary.txt", b"after\n");
    let config = checkout.root.join(".git/config");
    let settings = format!(
        "{}[core]\n\tworktree = {1}\n[include]\n\tpath = {1}/config\n",
        std::fs::read_to_string(&config).expect("the checkout's settings"),
        elsewhere.display()
    );
    std::fs::write(&config, settings).expect("the checkout's settings");

    assert_eq!(
        files(&published(&checkout).await),
        [("ordinary.txt", Some(b"after\n".to_vec()))]
    );
}

// Value: protects=no file of another folder is reached through the object
// store; seam=the list a repository names other object folders in, kept inside
// the checkout or linked out of the workspace.
#[tokio::test]
async fn a_checkout_that_borrows_its_objects_is_refused() {
    const BORROWED: &str = "[agentsfleetd_refused] The change could not be published: the repository keeps its Git objects in another folder (.git/objects/info/alternates), so its files cannot be read safely; clone it whole.";
    let checkout = Checkout::start().await;
    checkout.write(".git/objects/info/alternates", b"/somewhere/else\n");
    assert_eq!(read(&checkout).await.expect_err("refused").text, BORROWED);

    let list = checkout.root.join(".git/objects/info/alternates");
    std::fs::remove_file(&list).expect("the list goes");
    let outside = checkout.outside("alternates");
    std::fs::write(&outside, "/somewhere/else\n").expect("the list outside");
    std::os::unix::fs::symlink(&outside, &list).expect("the link out");
    assert_eq!(read(&checkout).await.expect_err("refused").text, BORROWED);
}

// Value: protects=a folder inside the change is never followed out of the
// checkout; seam=a file's own folder swapped for a link.
#[tokio::test]
async fn a_folder_swapped_for_a_link_is_refused_as_the_link_it_is() {
    let mut checkout = Checkout::start().await;
    checkout.write("folder/file.txt", b"inside\n");
    checkout.git(&["add", "folder"]);
    checkout.rebase();
    let outside = checkout.outside("folder");
    std::fs::create_dir(&outside).expect("the folder outside");
    std::fs::write(outside.join("file.txt"), "outside\n").expect("the file outside");
    std::fs::remove_dir_all(checkout.root.join("folder")).expect("the folder goes");
    std::os::unix::fs::symlink(&outside, checkout.root.join("folder")).expect("the link");

    assert_eq!(
        read(&checkout).await.expect_err("refused").text,
        "[agentsfleetd_refused] The change could not be published: \"folder\" is a symbolic link, and only ordinary files can be added, changed or deleted."
    );
}
