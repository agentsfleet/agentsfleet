//! `apply_patch` moves a file without losing it when the old name and the
//! new one are two names of one file.

use super::faulty_disk::Faulty;
use super::*;

#[cfg(unix)]
#[tokio::test]
async fn a_move_onto_another_name_of_the_same_file_keeps_the_file() -> std::io::Result<()> {
    let desk = Desk::new();
    desk.put("target.txt", "a\n");
    std::os::unix::fs::symlink(desk.path("target.txt"), desk.path("link.txt"))?;
    let tools = desk.tools(false);
    let patch = wrapped("*** Update File: target.txt\n*** Move to: link.txt\n@@\n-a\n+b");

    let moved = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(moved.error_code, None, "{}", moved.text);
    assert_eq!(
        desk.text("target.txt").as_deref(),
        Some("b\n"),
        "the file the link names is still there, updated"
    );
    assert_eq!(desk.text("link.txt").as_deref(), Some("b\n"));
    Ok(())
}

/// With its text unchanged, nothing the move writes shows whether the two
/// names are one file, so it is refused before anything is written.
#[cfg(unix)]
#[tokio::test]
async fn a_move_that_changes_no_text_onto_a_name_holding_the_same_text_is_refused()
-> std::io::Result<()> {
    let desk = Desk::new();
    desk.put("target.txt", "a\n");
    std::os::unix::fs::symlink(desk.path("target.txt"), desk.path("link.txt"))?;
    desk.put("twin.txt", "a\n");
    let tools = desk.tools(false);

    for to in ["link.txt", "twin.txt"] {
        let patch = wrapped(&format!(
            "*** Update File: target.txt\n*** Move to: {to}\n@@\n-a\n+a"
        ));
        let refused = call(&tools, "apply_patch", json!({"patch": patch})).await;

        assert_eq!(code(&refused), Some("patch_invalid"), "{}", refused.text);
        assert_eq!(
            refused.text,
            format!(
                "[patch_invalid] target.txt and {to} hold the same text and may be one file \
                 under two names; nothing was moved"
            )
        );
        assert_eq!(desk.text("target.txt").as_deref(), Some("a\n"));
        assert_eq!(desk.text(to).as_deref(), Some("a\n"));
    }
    Ok(())
}

#[tokio::test]
async fn a_move_that_changes_no_text_to_a_new_name_moves_the_file() {
    let desk = Desk::new();
    desk.put("old.txt", "a\n");
    let tools = desk.tools(false);
    let patch = wrapped("*** Update File: old.txt\n*** Move to: new.txt\n@@\n-a\n+a");

    let moved = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(moved.error_code, None, "{}", moved.text);
    assert_eq!(desk.text("new.txt").as_deref(), Some("a\n"));
    assert_eq!(desk.text("old.txt"), None);
}

#[tokio::test]
async fn a_move_onto_another_file_replaces_it_and_removes_the_old_name() {
    let desk = Desk::new();
    desk.put("old.txt", "a\n");
    desk.put("new.txt", "something else\n");
    let tools = desk.tools(false);
    let patch = wrapped("*** Update File: old.txt\n*** Move to: new.txt\n@@\n-a\n+b");

    let moved = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(moved.error_code, None, "{}", moved.text);
    assert_eq!(desk.text("new.txt").as_deref(), Some("b\n"));
    assert_eq!(desk.text("old.txt"), None);
}

/// Every hunk is checked before one is written, a move that cannot be told
/// from a rename onto itself included: the file an earlier hunk adds is not
/// there after the refusal.
#[tokio::test]
async fn a_move_refused_in_a_patch_leaves_every_other_hunk_unwritten() {
    let desk = Desk::new();
    desk.put("old.txt", "a\n");
    desk.put("twin.txt", "a\n");
    let tools = desk.tools(false);
    let patch = wrapped(
        "*** Add File: added.txt\n+new\n\
         *** Update File: old.txt\n*** Move to: twin.txt\n@@\n-a\n+a",
    );

    let refused = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(code(&refused), Some("patch_invalid"), "{}", refused.text);
    assert_eq!(desk.text("added.txt"), None);
    assert_eq!(desk.text("old.txt").as_deref(), Some("a\n"));
}

#[tokio::test]
async fn a_move_onto_a_directory_reads_why_and_leaves_the_file() {
    let desk = Desk::new();
    desk.put("old.txt", "a\n");
    desk.put("taken/inside.txt", "b\n");
    let tools = desk.tools(false);
    let patch = wrapped("*** Update File: old.txt\n*** Move to: taken\n@@\n-a\n+a");

    let refused = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(
        refused.text,
        "[sandbox_unavailable] taken is not a regular file"
    );
    assert_eq!(desk.text("old.txt").as_deref(), Some("a\n"));
}

/// The old name cannot be read once the new one is written, so nothing says
/// whether they are one file. Neither is removed, and the answer says both
/// are there.
#[tokio::test]
async fn a_move_whose_old_name_cannot_be_read_back_leaves_both_and_says_so() {
    let desk = Desk::new();
    desk.put("old.txt", "a\n");
    let env = Faulty::over(&desk).losing("old.txt");
    let config = ToolsConfig::new(["apply_patch"]).expect("one name");
    let tools = Tools::builder()
        .with_env(&env)
        .build(&config)
        .expect("the environment is given");
    let patch = wrapped("*** Update File: old.txt\n*** Move to: new.txt\n@@\n-a\n+b");

    let failed = call(&tools, "apply_patch", json!({"patch": patch})).await;

    assert_eq!(
        failed.text,
        "[sandbox_unavailable] the disk is failing; new.txt was written and old.txt is still there"
    );
    assert_eq!(desk.text("old.txt").as_deref(), Some("a\n"));
    assert_eq!(desk.text("new.txt").as_deref(), Some("b\n"));
}
