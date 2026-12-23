//! What an edit changed, reported at the end of its output.
//!
//! Each file's path and the lines it added and removed, so whoever records
//! the call reads the counts there rather than working them out from the
//! call's arguments.
//!
//! The report is the output's last block: a [`HEADER`] line, then one line
//! per file, the path as a JSON string so a path holding a line break stays
//! on its line. [`reported`] reads the block after the last header, so text
//! a path put in the output's earlier lines cannot add a file to it. A path's
//! control characters are written escaped, as `\n`, and a report line whose
//! path holds one is not a change, so no path read back can break a line of
//! whatever shows it.

use std::borrow::Cow;

use imara_diff::{Algorithm, Diff, InternedInput};

use super::{ApplyPatch, FileEdit, FileWrite};
use crate::tools::Handler;
use crate::tools::env::Env;

/// The line the report starts with.
pub const HEADER: &str = "Lines changed:";

/// The tools that edit files, each ending a successful answer with a report.
pub const EDITS: [&str; 3] = [FileWrite::NAME, FileEdit::NAME, ApplyPatch::NAME];

/// One file an edit changed, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The file, as the call named it.
    pub path: String,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
}

impl Change {
    /// `path` going from `before` to `after`, counted by a line diff.
    #[must_use]
    pub fn between(path: &str, before: &str, after: &str) -> Self {
        let mut lines = InternedInput::default();
        lines.update_before(before.lines());
        lines.update_after(after.lines());
        let diff = Diff::compute(Algorithm::Myers, &lines);
        Self {
            path: path.to_owned(),
            added: diff.count_additions().into(),
            removed: diff.count_removals().into(),
        }
    }

    /// The change's report line: the path, its control characters escaped,
    /// as JSON, then `+added -removed`.
    fn line(&self) -> String {
        let path = serde_json::Value::from(escaped(&self.path));
        format!("{path} +{} -{}", self.added, self.removed)
    }

    /// The change one report line names; none when the line is not one, or
    /// its path holds a control character, which no report writes.
    fn parse(line: &str) -> Option<Self> {
        let mut paths = serde_json::Deserializer::from_str(line).into_iter::<String>();
        let path = paths.next()?.ok()?;
        if path.contains(char::is_control) {
            return None;
        }
        let counts = line.get(paths.byte_offset()..)?.strip_prefix(" +")?;
        let (added, removed) = counts.split_once(" -")?;
        Some(Self {
            path,
            added: added.parse().ok()?,
            removed: removed.parse().ok()?,
        })
    }
}

/// `path` with each control character written as its escape, such as `\n`
/// for a line break.
fn escaped(path: &str) -> Cow<'_, str> {
    if !path.contains(char::is_control) {
        return Cow::Borrowed(path);
    }
    let escape = |character: char| -> String {
        if character.is_control() {
            character.escape_default().collect()
        } else {
            character.into()
        }
    };
    Cow::Owned(path.chars().map(escape).collect())
}

/// `text` with the report of `changes` after it; `text` alone when nothing
/// changed.
#[must_use]
pub fn report(text: &str, changes: &[Change]) -> String {
    if changes.is_empty() {
        return text.to_owned();
    }
    let lines: Vec<String> = changes.iter().map(Change::line).collect();
    format!("{text}\n{HEADER}\n{}", lines.join("\n"))
}

/// The changes the report at the end of `output` names, in order; none when
/// the output carries no report, or its report holds a line that is not one.
#[must_use]
pub fn reported(output: &str) -> Vec<Change> {
    let marker = format!("\n{HEADER}\n");
    let Some((_, block)) = output.rsplit_once(&marker) else {
        return Vec::new();
    };
    block
        .lines()
        .map(Change::parse)
        .collect::<Option<Vec<Change>>>()
        .unwrap_or_default()
}

/// The text at `path` before a write replaces it: empty for a file that is
/// not there, none for one that cannot be read whole as text, whose lines
/// cannot be counted.
pub(crate) async fn before(env: &dyn Env, path: &str) -> Option<String> {
    match env.read_file(path, env.max_read_bytes()).await {
        Ok(fetched) if !fetched.truncated => String::from_utf8(fetched.data.to_vec()).ok(),
        Ok(_longer) => None,
        Err(failure) if failure.is_not_found() => Some(String::new()),
        Err(_unread) => None,
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
