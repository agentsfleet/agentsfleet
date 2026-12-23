//! The file tools over a disk that refuses every write.

use super::faulty_disk::{FAILING, Faulty};
use super::*;

/// An edit and a patch's removal the disk refuses each read the disk's
/// refusal, and the file stays as it was.
#[tokio::test]
async fn an_edit_or_a_removal_the_disk_refuses_reads_its_refusal() {
    let desk = Desk::new();
    desk.put("f.txt", "a\nb\n");
    let env = Faulty::over(&desk).refusing_changes();
    let config = ToolsConfig::new(["file_edit", "apply_patch"]).expect("two names");
    let tools = Tools::builder()
        .with_env(&env)
        .build(&config)
        .expect("the environment is given");

    let edited = call(
        &tools,
        "file_edit",
        json!({"path": "f.txt", "edits": [{"old_text": "a", "new_text": "A"}]}),
    )
    .await;
    let patched = call(
        &tools,
        "apply_patch",
        json!({"patch": "*** Begin Patch\n*** Delete File: f.txt\n*** End Patch"}),
    )
    .await;

    let refusal = format!("[sandbox_unavailable] {FAILING}");
    assert_eq!(edited.text, refusal);
    assert_eq!(patched.text, refusal);
    assert_eq!(desk.text("f.txt").as_deref(), Some("a\nb\n"));
}

/// Two hunks on the one path count their lines together under it.
#[tokio::test]
async fn apply_patch_counts_two_hunks_on_one_path_together() {
    let desk = Desk::new();
    desk.put("f.txt", "a\nb\n");
    let tools = desk.tools(false);
    let patch = "*** Begin Patch\n\
                 *** Update File: f.txt\n\
                 -a\n\
                 +A\n\
                 *** Update File: f.txt\n\
                 @@ A\n\
                 -b\n\
                 +B\n\
                 *** End Patch";

    let output = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(
        output.text,
        "Success. Updated the following files:\nM f.txt\nM f.txt\nLines changed:\n\"f.txt\" +2 -2"
    );
    assert_eq!(desk.text("f.txt").as_deref(), Some("A\nB\n"));
}

/// A glob too large to compile is refused as an argument, and nothing is
/// searched.
#[tokio::test]
async fn a_glob_too_large_to_compile_is_refused() {
    let desk = Desk::new();
    tree(&desk);
    let tools = desk.tools(false);
    let huge = "?".repeat(1_000_000);

    let found = call(&tools, "find", json!({"pattern": huge})).await;

    assert_eq!(code(&found), Some("invalid_arguments"), "{}", found.text);
}
