//! Landing a patch's move: the file's new text under its new name and its old
//! name gone, without losing the file when both names are one file.
//!
//! Two paths can name one file: a link and its target, or two spellings on a
//! file system that folds case. Removing the old name would then remove what
//! was just written under the new one. No environment call says whether two
//! paths are one file, so the text tells: one file reads back under its old
//! name what was written under its new one. A move that changes no text has
//! nothing to read back, so it goes ahead only when the new name is free or
//! holds other text, and is refused before any write when it cannot tell.

use bytes::Bytes;

use super::failed;
use crate::tool::ToolOutput;
use crate::tools::code;
use crate::tools::env::Env;

/// What a move that cannot be told from a rename of a file onto itself reads
/// back, after both paths.
const MAY_BE_ONE: &str =
    "hold the same text and may be one file under two names; nothing was moved";

/// The refusal of a move whose two names may be one file.
pub(super) fn may_be_one(from: &str, to: &str) -> ToolOutput {
    let detail = format!("{from} and {to} {MAY_BE_ONE}");
    ToolOutput::failed(code::PATCH_INVALID, &detail)
}

/// Leaves `text` at `to` and removes `from`, whose text was `before`. `from`
/// stays when it is `to` under another name.
pub(super) async fn land(
    env: &dyn Env,
    from: &str,
    to: &str,
    before: &str,
    text: &str,
) -> Result<(), ToolOutput> {
    if text == before && holds(env, to, before).await? {
        return Err(may_be_one(from, to));
    }
    env.write_file(to, Bytes::copy_from_slice(text.as_bytes()))
        .await
        .map_err(|failure| failed(&failure))?;
    let both_left = |mut refused: ToolOutput| {
        refused.text = format!(
            "{}; {to} was written and {from} is still there",
            refused.text
        );
        refused
    };
    if text != before && holds(env, from, text).await.map_err(both_left)? {
        // The write reached the old name too: one file, holding the new text.
        return Ok(());
    }
    let removed = env.delete_file(from).await;
    removed.map_err(|failure| both_left(failed(&failure)))
}

/// Whether the file at `path` holds exactly `text`. A path with no file holds
/// nothing.
pub(super) async fn holds(env: &dyn Env, path: &str, text: &str) -> Result<bool, ToolOutput> {
    match env.read_file(path, env.max_read_bytes()).await {
        Ok(read) => Ok(!read.truncated && read.data.as_ref() == text.as_bytes()),
        Err(missing) if missing.is_not_found() => Ok(false),
        Err(unread) => Err(failed(&unread)),
    }
}
