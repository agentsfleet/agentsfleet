//! `apply_patch` moves a file without losing it when the old name and the
//! new one are two names of one file.

use super::*;

/// A desk holding `target.txt` and `link.txt`, a link to it: two names of
/// one file on any file system.
#[cfg(unix)]
fn linked(text: &str) -> std::io::Result<Desk> {
    let desk = Desk::new();
    desk.put("target.txt", text);
    std::os::unix::fs::symlink(desk.path("target.txt"), desk.path("link.txt"))?;
    Ok(desk)
}

#[cfg(unix)]
#[tokio::test]
async fn a_move_onto_another_name_of_the_same_file_keeps_the_file() -> std::io::Result<()> {
    let desk = linked("a\n")?;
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
    let desk = linked("a\n")?;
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
