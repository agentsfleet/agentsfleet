//! Publisher and restorer use the same complete link-graph rules.

use af_wire::durable_task::CheckpointEntry;

use crate::{Result, error};

/// Only guest capture has an absolute mount point. Leave relative links
/// unchanged and keep foreign roots subject to the usual refusal.
pub(super) fn relativize(path: &str, target: &mut String) -> Result<()> {
    let Some(mut suffix) = beneath(target, af_guest_wire::WORKSPACE_ROOT) else {
        return Ok(());
    };
    super::files::valid_path_text(target)?;
    // Only the known parent directories are safe to cancel. A later
    // component before `..` may itself be a link in the merged tree.
    let mut relative = String::new();
    let mut cursor = path;
    while let Some((dir, rest)) = cursor.split_once('/') {
        cursor = rest;
        if relative.is_empty()
            && let Some(shorter) = beneath(suffix, dir)
        {
            suffix = shorter;
        } else {
            relative.push_str("../");
        }
    }
    relative.push_str(if suffix.is_empty() { "." } else { suffix });
    *target = relative;
    Ok(())
}

/// Match a whole directory name and preserve the unconsumed path,
/// including a trailing slash that requires the target to be a directory.
fn beneath<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)
        .filter(|tail| tail.is_empty() || tail.starts_with('/'))
        .map(|tail| tail.trim_start_matches('/'))
}

/// Capture and restore check the links in the complete, resolved manifest.
pub(super) fn validate_entries<'a>(
    entries: impl Iterator<Item = &'a CheckpointEntry>,
) -> Result<()> {
    validate(entries.filter_map(|entry| match entry {
        CheckpointEntry::Symlink { path, target } => Some((path.as_str(), target.as_str())),
        CheckpointEntry::File(_)
        | CheckpointEntry::Directory { .. }
        | CheckpointEntry::Remove { .. } => None,
    }))
}

/// Check individual targets before the shared graph resolver follows their components.
pub(super) fn validate<'a>(links: impl Iterator<Item = (&'a str, &'a str)>) -> Result<()> {
    let links = links
        .map(|(path, target)| {
            super::files::valid_link(path, target)?;
            Ok((path, target))
        })
        .collect::<Result<Vec<_>>>()?;
    af_validate::checkpoint_links(links.into_iter())
        .map_err(|source| error::boundary("checkpoint link graph is invalid", source))
}
