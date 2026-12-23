//! `grep` over a file that is not text: a NUL byte marks it binary and stops
//! its search.

use super::*;

/// Lines enough to run well past what the searcher reads at once, so a byte
/// after them is met only once the first lines were searched.
const PAST_ONE_READ: usize = 200_000;

#[tokio::test]
async fn grep_passes_over_a_file_that_holds_a_nul_byte() {
    let desk = Desk::new();
    desk.put("blob.bin", b"TODO head\n\0\x01 TODO tail\n");
    desk.put("plain.txt", "TODO plain\n");
    let tools = desk.tools(false);

    let found = call(&tools, "grep", json!({"pattern": "TODO"})).await;
    let alone = call(
        &tools,
        "grep",
        json!({"pattern": "TODO", "path": "blob.bin"}),
    )
    .await;
    let limited = call(&tools, "grep", json!({"pattern": "TODO", "limit": 1})).await;

    assert_eq!(found.text, "plain.txt:1: TODO plain");
    assert_eq!(alone.text, "");
    assert_eq!(
        limited.text, "plain.txt:1: TODO plain",
        "a binary file's lines count for nothing against the limit"
    );
}

/// The searcher reads a file a piece at a time and stops at the piece that
/// holds the byte. A line it found in an earlier piece is already answered;
/// nothing from that piece on is.
#[tokio::test]
async fn grep_stops_at_a_nul_byte_it_meets_after_lines_it_already_found() {
    let desk = Desk::new();
    let filler = "filler\n".repeat(PAST_ONE_READ);
    desk.put(
        "late.bin",
        format!("TODO early\n{filler}TODO near\n\0\nTODO after\n"),
    );
    desk.put("plain.txt", "TODO plain\n");
    let tools = desk.tools(false);

    let found = call(&tools, "grep", json!({"pattern": "TODO"})).await;

    assert_eq!(
        found.text,
        "late.bin:1: TODO early\nplain.txt:1: TODO plain"
    );
}
