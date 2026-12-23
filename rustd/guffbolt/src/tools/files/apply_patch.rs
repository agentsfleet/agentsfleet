//! `apply_patch`: the patch grammar, applied through the environment's
//! file calls.
//!
//! The parser and the chunk matching are vendored, copied at a pinned
//! commit (`../../../vendor/apply_patch/NOTICE`). What is ours: the path gate on
//! every hunk, the reads and writes through the environment, and each file's
//! lines added and removed (`super::changes`). Every hunk is read and computed before the first
//! write, each from what the hunks before it leave, applied one after
//! another: a patch with a hunk that does not apply changes nothing.
//! That check knows a file by the path a hunk spells, and a link inside the
//! working directory gives one file a second spelling, so an update lands by reading
//! its file again and applying its chunks to what is there. A write the
//! environment refuses partway, or an update that no longer applies to the
//! file it lands on, is reported, and the hunks before it stay landed. A hunk
//! whose result is longer than one read carries is refused as it is planned:
//! landing re-reads a file whole, so a later hunk on a file an earlier one
//! grew past the cap would leave the patch half landed.

use std::path::Path;

use bytes::Bytes;
use schemars::JsonSchema;
use serde::Deserialize;

use super::changes::{Change, report};
use super::overlay::{Overlay, key};
use super::{Answer, failed, inside, moved, settled, too_long, whole};
use crate::tool::ToolOutput;
use crate::tools::env::Env;
use crate::tools::{Context, Handler, code};

#[path = "../../../vendor/apply_patch/mod.rs"]
mod grammar;

use self::grammar::{Hunk, UpdateFileChunk};

/// How the answer starts, worded as models are trained to read it.
const UPDATED: &str = "Success. Updated the following files:";
/// What a patch refused as it landed reads after why, before the files its
/// earlier hunks changed.
const PART_WAY: &str = "Send only the rest of the patch. These files are already written:";
/// How each file is listed: added, modified, deleted.
const ADDED: char = 'A';
const MODIFIED: char = 'M';
const DELETED: char = 'D';

/// `apply_patch`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    /// The patch: `*** Begin Patch`, then hunks, then `*** End Patch`. A hunk
    /// is `*** Add File: <path>` with `+` lines, `*** Delete File: <path>`,
    /// or `*** Update File: <path>` with `@@ <context>` markers and ` `, `-`
    /// and `+` lines; `*** Move to: <path>` after an update renames the file.
    /// Paths are relative to the working directory.
    patch: String,
}

/// One hunk, read and computed, waiting to land.
#[derive(Debug)]
enum Planned<'hunk> {
    Add {
        path: &'hunk str,
        contents: &'hunk str,
    },
    Delete {
        path: &'hunk str,
        lines: usize,
    },
    Update {
        path: &'hunk str,
        moved_to: Option<&'hunk str>,
        /// Applied again as the hunk lands, to the file as it is then.
        chunks: &'hunk [UpdateFileChunk],
        added: usize,
        removed: usize,
    },
}

impl Planned<'_> {
    /// How the summary lists this hunk: its mark, and the path it leaves.
    fn listed(&self) -> (char, &str) {
        match self {
            Self::Add { path, .. } => (ADDED, path),
            Self::Delete { path, .. } => (DELETED, path),
            Self::Update { path, moved_to, .. } => (MODIFIED, moved_to.unwrap_or(path)),
        }
    }

    /// The lines this hunk adds and removes.
    fn counts(&self) -> (usize, usize) {
        match self {
            Self::Add { contents, .. } => (contents.lines().count(), 0),
            Self::Delete { lines, .. } => (0, *lines),
            Self::Update { added, removed, .. } => (*added, *removed),
        }
    }
}

backed! {
    /// Applies a patch.
    ApplyPatch over Env
}

impl Handler for ApplyPatch<'_> {
    const NAME: &'static str = "apply_patch";
    const DESCRIPTION: &'static str = "Edit files using add, update or delete hunks in one patch. Paths are relative to the \
        working directory. Every hunk is checked before changes are written. The answer lists \
        the files and line counts. Prefer file_edit for a single exact replacement or file_write \
        to create or replace a whole file.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"patch":"*** Begin Patch\n*** Add File: notes.md\n+Ready for review.\n*** End Patch"}"#,
    ];
    type Arguments = Patch;

    async fn run(&self, arguments: Patch, _context: Context<'_>) -> ToolOutput {
        settled(apply(self.backend, &arguments.patch).await)
    }
}

async fn apply(env: &dyn Env, patch: &str) -> Answer {
    let hunks = grammar::parse_patch(patch).map_err(invalid)?;
    if hunks.is_empty() {
        return Err(invalid("the patch changes no file"));
    }
    let mut planned = Vec::with_capacity(hunks.len());
    let mut overlay = Overlay::default();
    for hunk in &hunks {
        planned.push(plan(env, &mut overlay, hunk).await?);
    }
    let mut notes = Vec::new();
    for (landed, step) in planned.iter().enumerate() {
        let note = land(env, step).await;
        notes.extend(
            note.map_err(|refused| part_way(refused, planned.get(..landed).unwrap_or_default()))?,
        );
    }
    notes.insert(0, summary(&planned));
    Ok(ToolOutput::succeeded(notes.join("\n")))
}

/// A patch that does not parse, or a hunk whose lines are not in its file.
fn invalid(why: impl std::fmt::Display) -> ToolOutput {
    ToolOutput::failed(code::PATCH_INVALID, &why.to_string())
}

/// `hunk` read and computed from what the hunks before it leave in
/// `overlay`, every path checked, nothing written.
async fn plan<'hunk>(
    env: &dyn Env,
    overlay: &mut Overlay,
    hunk: &'hunk Hunk,
) -> Result<Planned<'hunk>, ToolOutput> {
    match hunk {
        Hunk::AddFile { path, contents } => {
            let path = inside(env, named(path))?;
            fits(env, path, contents)?;
            overlay.leave(path, Some(contents.clone()));
            Ok(Planned::Add { path, contents })
        }
        Hunk::DeleteFile { path } => {
            let path = inside(env, named(path))?;
            let text = overlay.text(env, path).await?;
            overlay.leave(path, None);
            Ok(Planned::Delete {
                path,
                lines: text.lines().count(),
            })
        }
        Hunk::UpdateFile {
            path,
            move_path,
            chunks,
        } => plan_update(env, overlay, path, move_path.as_deref(), chunks).await,
    }
}

/// An update hunk, checked as [`plan`] checks each: its chunks fit the file,
/// its result fits one read, and its move, if it has one, loses no file.
async fn plan_update<'hunk>(
    env: &dyn Env,
    overlay: &mut Overlay,
    path: &'hunk Path,
    move_path: Option<&'hunk Path>,
    chunks: &'hunk [UpdateFileChunk],
) -> Result<Planned<'hunk>, ToolOutput> {
    let path = inside(env, named(path))?;
    // A move to the path the file already has is an update: landing
    // it as a move would delete what it just wrote.
    let moved_to = move_path
        .map(named)
        .map(|to| inside(env, to))
        .transpose()?
        .filter(|to| key(to) != key(path));
    let original = overlay.text(env, path).await?;
    let updated = grammar::updated(path, &original, chunks).map_err(invalid)?;
    fits(env, moved_to.unwrap_or(path), &updated.contents)?;
    if let Some(to) = moved_to
        && updated.contents == original
        && overlay.holds(env, to, &original).await?
    {
        return Err(moved::may_be_one(moved::NOTHING_CHANGED, path, to));
    }
    overlay.update(path, moved_to, &updated.contents);
    Ok(Planned::Update {
        path,
        moved_to,
        chunks,
        added: updated.added,
        removed: updated.removed,
    })
}

/// A hunk's path as text; the patch was text, so it always is.
fn named(path: &Path) -> &str {
    path.to_str().unwrap_or_default()
}

/// Refuses a hunk leaving `text` at `path` when `whole` could not read it
/// back from `env`: `land` re-reads every update, so the cap on a read is the
/// cap on a write, and the refusal reads as a read's does.
fn fits(env: &dyn Env, path: &str, text: &str) -> Result<(), ToolOutput> {
    let most = env.max_read_bytes();
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > most {
        return Err(too_long(path, most));
    }
    Ok(())
}

/// Lands one planned hunk. An update applies its chunks to its file as it is
/// now rather than writing the text planned for it: hunks through a link and
/// through its target were each planned from the file before either landed,
/// so the second's planned text would undo the first. Answers what the model
/// reads beside the summary, when the hunk left something it would not say.
async fn land(env: &dyn Env, planned: &Planned<'_>) -> Result<Option<String>, ToolOutput> {
    match planned {
        Planned::Add { path, contents } => write(env, path, contents).await?,
        Planned::Delete { path, .. } => delete(env, path).await?,
        Planned::Update {
            path,
            moved_to,
            chunks,
            ..
        } => {
            let now = whole(env, path).await?;
            let updated = grammar::updated(path, &now, chunks).map_err(invalid)?;
            // Planning held each spelling under the cap; two spellings of one
            // file, a link and its target, can still cross it together here.
            fits(env, moved_to.unwrap_or(path), &updated.contents)?;
            if let Some(to) = moved_to {
                return moved::land(env, path, to, &now, &updated.contents).await;
            }
            write(env, path, &updated.contents).await?;
        }
    }
    Ok(None)
}

/// Writes `text` to `path`; a refusal reads in the environment's words.
async fn write(env: &dyn Env, path: &str, text: &str) -> Result<(), ToolOutput> {
    env.write_file(path, Bytes::copy_from_slice(text.as_bytes()))
        .await
        .map_err(|failure| failed(&failure))
}

/// Removes `path`; a refusal reads in the environment's words.
async fn delete(env: &dyn Env, path: &str) -> Result<(), ToolOutput> {
    env.delete_file(path)
        .await
        .map_err(|failure| failed(&failure))
}

/// `refused`, naming the files the hunks before it changed. Read alone, it
/// would have the model send the whole patch again.
fn part_way(mut refused: ToolOutput, landed: &[Planned<'_>]) -> ToolOutput {
    if !landed.is_empty() {
        refused.text.push('\n');
        refused.text.push_str(&listing(PART_WAY, landed));
    }
    refused
}

/// `head`, then each file `planned` leaves, under its mark.
fn listing(head: &str, planned: &[Planned<'_>]) -> String {
    let mut text = head.to_owned();
    for mark in [ADDED, MODIFIED, DELETED] {
        for (_mark, path) in planned
            .iter()
            .map(Planned::listed)
            .filter(|(listed, _path)| *listed == mark)
        {
            text.push('\n');
            text.push(mark);
            text.push(' ');
            text.push_str(path);
        }
    }
    text
}

/// What the model reads back: the summary, then each file's lines added
/// and removed, a file several hunks touched counted once.
fn summary(planned: &[Planned<'_>]) -> String {
    let text = listing(UPDATED, planned);
    let mut changes: Vec<Change> = Vec::new();
    for hunk in planned {
        let (_mark, path) = hunk.listed();
        let (added, removed) = hunk.counts();
        let added = u64::try_from(added).unwrap_or(u64::MAX);
        let removed = u64::try_from(removed).unwrap_or(u64::MAX);
        if let Some(change) = changes.iter_mut().find(|change| change.path == path) {
            change.added = change.added.saturating_add(added);
            change.removed = change.removed.saturating_add(removed);
        } else {
            changes.push(Change {
                path: path.to_owned(),
                added,
                removed,
            });
        }
    }
    report(&text, &changes)
}

#[cfg(test)]
#[path = "apply_patch_chunk_tests.rs"]
mod chunk_tests;

#[cfg(test)]
#[test]
fn the_offered_patch_example_has_valid_hunks() -> Result<(), serde_json::Error> {
    for input in ApplyPatch::EXAMPLES {
        let arguments: Patch = serde_json::from_str(input)?;
        assert!(grammar::parse_patch(&arguments.patch).is_ok_and(|hunks| !hunks.is_empty()));
    }
    Ok(())
}
