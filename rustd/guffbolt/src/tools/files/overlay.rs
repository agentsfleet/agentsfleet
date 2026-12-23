//! What a patch's files hold as its hunks are planned, before any is written.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use super::{moved, whole};
use crate::tool::ToolOutput;
use crate::tools::code;
use crate::tools::env::Env;

/// What a hunk on a path an earlier hunk moved away or deleted reads back
/// after the path.
const REMOVED_EARLIER: &str = "was moved or deleted earlier in this patch";

/// What the hunks planned so far leave at each path they touched, by its
/// spelling with `./` dropped: the text, or `None` where one moved the file
/// away or deleted it. A later hunk on that path starts from here.
#[derive(Debug, Default)]
pub(super) struct Overlay(BTreeMap<PathBuf, Option<String>>);

impl Overlay {
    /// The text at `path`: what an earlier hunk left, or the file itself.
    pub(super) async fn text(&self, env: &dyn Env, path: &str) -> Result<String, ToolOutput> {
        match self.0.get(&key(path)) {
            Some(Some(text)) => Ok(text.clone()),
            Some(None) => Err(ToolOutput::failed(
                code::FILE_NOT_FOUND,
                &format!("{path} {REMOVED_EARLIER}"),
            )),
            None => whole(env, path).await,
        }
    }

    /// Whether `path` holds exactly `text` once the hunks before this land.
    pub(super) async fn holds(
        &self,
        env: &dyn Env,
        path: &str,
        text: &str,
    ) -> Result<bool, ToolOutput> {
        match self.0.get(&key(path)) {
            Some(left) => Ok(left.as_deref() == Some(text)),
            None => moved::holds(env, path, text).await,
        }
    }

    /// Records what `path` holds once the hunk being planned lands.
    pub(super) fn leave(&mut self, path: &str, text: Option<String>) {
        self.0.insert(key(path), text);
    }

    /// Records `path` updated to `text`, and moved to `moved_to` when the
    /// hunk names a new path.
    pub(super) fn update(&mut self, path: &str, moved_to: Option<&str>, text: &str) {
        if moved_to.is_some() {
            self.leave(path, None);
        }
        self.leave(moved_to.unwrap_or(path), Some(text.to_owned()));
    }
}

/// `path` as the overlay keys it: `src/a`, `./src/a` and `src/./a` are one
/// file.
pub(super) fn key(path: &str) -> PathBuf {
    Path::new(path)
        .components()
        .filter(|part| *part != Component::CurDir)
        .collect()
}
