//! The chunk matching the vendored parser does, on text alone.

use std::path::PathBuf;

use super::grammar::{ApplyPatchError, Hunk, ParseError, UpdateFileChunk, parse_patch, updated};

/// `original` with the one update hunk of `patch` applied: the contents and
/// the lines added and removed, or why the chunks did not apply. Every patch
/// here parses; the handler reads a parse error before it applies a chunk, so
/// one here reads as a chunk that did not apply.
fn applied(patch: &str, original: &str) -> Result<(String, usize, usize), ApplyPatchError> {
    let hunks = parse_patch(patch)
        .map_err(|error| ApplyPatchError::ComputeReplacements(error.to_string()))?;
    let Some(Hunk::UpdateFile { chunks, .. }) = hunks.first() else {
        return Err(ApplyPatchError::ComputeReplacements(
            "the patch holds one update hunk".to_owned(),
        ));
    };
    let updated = updated("f.txt", original, chunks)?;
    Ok((updated.contents, updated.added, updated.removed))
}

/// The one update hunk on `f.txt` that `chunks` make.
fn update(chunks: Vec<UpdateFileChunk>) -> Vec<Hunk> {
    vec![Hunk::UpdateFile {
        path: PathBuf::from("f.txt"),
        move_path: None,
        chunks,
    }]
}

/// Unique vendored chunk-matching branches: end-of-file seek, multi-chunk
/// context advancement, typographic punctuation matching, lone empty removal
/// insertion, and carriage-return preservation on an unterminated last line.
#[test]
fn vendored_chunk_matching_branches_apply_as_expected() {
    let cases = [
        (
            "end of file marker seeks from the end",
            concat!(
                "*** Begin Patch\n",
                "*** Update File: f.txt\n",
                "@@\n",
                "-x\n",
                "+Z\n",
                "*** End of File\n",
                "*** End Patch\n",
            ),
            "x\ny\nx\n",
            "x\ny\nZ\n",
            1,
            1,
        ),
        (
            "context marker moves each chunk past the one before",
            concat!(
                "*** Begin Patch\n",
                "*** Update File: f.txt\n",
                "@@\n",
                "-v\n",
                "+V1\n",
                "@@ k\n",
                "-v\n",
                "+V2\n",
                "*** End Patch\n",
            ),
            "k\nv\nk\nv\n",
            "k\nV1\nk\nV2\n",
            2,
            2,
        ),
        (
            "typographic punctuation matches its ASCII spelling",
            concat!(
                "*** Begin Patch\n",
                "*** Update File: f.txt\n",
                "@@\n",
                "-a-b'c\"d e\n",
                "+fixed\n",
                "*** End Patch\n",
            ),
            "zzz\na\u{2014}b\u{2019}c\u{201C}d\u{00A0}e\n",
            "zzz\nfixed\n",
            1,
            1,
        ),
        (
            "lone empty removal inserts at the cursor",
            concat!(
                "*** Begin Patch\n",
                "*** Update File: f.txt\n",
                "@@\n",
                "-\n",
                "+x\n",
                "*** End Patch\n",
            ),
            "a\n",
            "x\na\n",
            1,
            0,
        ),
        (
            "carriage-return file with an unterminated last line keeps its ending",
            concat!(
                "*** Begin Patch\n",
                "*** Update File: f.txt\n",
                "@@\n",
                "-b\n",
                "+B\n",
                "*** End Patch\n",
            ),
            "a\rb",
            "a\rB\r",
            1,
            1,
        ),
    ];

    for (case, patch, original, expected, added, removed) in cases {
        assert_eq!(
            applied(patch, original),
            Ok((expected.to_owned(), added, removed)),
            "{case}"
        );
    }
}

#[test]
fn a_change_after_the_end_of_file_marker_needs_a_new_context_marker() {
    let unmarked = concat!(
        "*** Begin Patch\n",
        "*** Update File: f.txt\n",
        "@@\n",
        "-x\n",
        "*** End of File\n",
        "+z\n",
        "*** End Patch\n",
    );
    assert_eq!(
        parse_patch(unmarked),
        Err(ParseError::InvalidHunkError {
            message: "Expected update hunk to start with a @@ context marker, got: '+z'".to_owned(),
            line_number: 6,
        })
    );

    let marked = concat!(
        "*** Begin Patch\n",
        "*** Update File: f.txt\n",
        "@@\n",
        "-x\n",
        "+X\n",
        "*** End of File\n",
        "@@ k\n",
        "-y\n",
        "+Y\n",
        "*** End Patch\n",
    );
    assert_eq!(
        parse_patch(marked),
        Ok(update(vec![
            UpdateFileChunk {
                old_lines: vec!["x".to_owned()],
                new_lines: vec!["X".to_owned()],
                is_end_of_file: true,
                ..UpdateFileChunk::default()
            },
            UpdateFileChunk {
                change_context: Some("k".to_owned()),
                old_lines: vec!["y".to_owned()],
                new_lines: vec!["Y".to_owned()],
                ..UpdateFileChunk::default()
            },
        ]))
    );
}
