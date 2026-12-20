//! Confined workspace walk for `fs/search` built purely on `cap_std::fs::Dir`.
//!
//! Never touches ambient filesystem paths (`WalkBuilder`), never follows
//! symlinks, never climbs above the workspace root for parent `.gitignore`
//! files, skips `.git`, and visits entries in deterministic lexicographical
//! order so bounded searches stop early without collecting the whole tree.

use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use cap_std::fs::{Dir, OpenOptions};
use globset::GlobSet;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use super::{confined, still_open};
use af_guest_wire::error::Result;

/// The directory a walk never enters.
const SKIPPED: &str = ".git";
/// Maximum recursion depth for confined workspace walks.
const MAX_DEPTH: usize = 256;
/// Maximum bytes read from any single `.gitignore` or `.git/info/exclude` file.
const MAX_IGNORE_BYTES: u64 = 256 * 1024;

/// Walks regular files at or below `inside` through `root`, evaluating
/// workspace-local `.gitignore` and `.git/info/exclude` rules without ever
/// following symlinks or leaving `root`.
///
/// When `max_files` is `Some(cap)`, stops as soon as `cap + 1` matching files
/// are found (setting the returned `truncated` flag) so OOM-exempt listings
/// never allocate unbounded path vectors.
pub(super) fn walk_files(
    root: &Dir,
    inside: &Path,
    asked: &str,
    glob: Option<&GlobSet>,
    closed: &AtomicBool,
    max_files: Option<usize>,
) -> Result<(Vec<(String, PathBuf)>, bool)> {
    let metadata = root.symlink_metadata(inside).map_err(confined)?;
    if !metadata.is_dir() {
        let mut out = Vec::new();
        if metadata.is_file() && glob.is_none_or(|g| g.is_match(asked)) {
            out.push((asked.to_owned(), inside.to_owned()));
        }
        return Ok((out, false));
    }
    let mut ignores = Vec::new();
    if let Some(exclude) = load_ignore_file(root, Path::new(".git/info/exclude"), Path::new("")) {
        ignores.push(exclude);
    }
    // Load ancestor `.gitignore` files strictly within the workspace root down to `inside`.
    let mut prefix = PathBuf::new();
    if let Some(root_gi) = load_ignore_file(root, Path::new(".gitignore"), Path::new("")) {
        ignores.push(root_gi);
    }
    let mut cur_dir = root.try_clone()?;
    for component in inside.components() {
        let Component::Normal(part) = component else {
            continue;
        };
        cur_dir = cur_dir.open_dir(part).map_err(confined)?;
        prefix.push(part);
        if let Some(gi) = load_ignore_file(&cur_dir, Path::new(".gitignore"), &prefix) {
            ignores.push(gi);
        }
    }
    let mut out = Vec::new();
    let mut truncated = false;
    let mut ctx = WalkCtx {
        inside,
        glob,
        closed,
        max_files,
        out: &mut out,
        truncated: &mut truncated,
    };
    walk_dir(&cur_dir, &prefix, Path::new(""), &mut ignores, 0, &mut ctx);
    Ok((out, truncated))
}

struct WalkCtx<'a> {
    inside: &'a Path,
    glob: Option<&'a GlobSet>,
    closed: &'a AtomicBool,
    max_files: Option<usize>,
    out: &'a mut Vec<(String, PathBuf)>,
    truncated: &'a mut bool,
}

fn walk_dir(
    dir: &Dir,
    rel_from_root: &Path,
    rel_from_inside: &Path,
    ignores: &mut Vec<Gitignore>,
    depth: usize,
    ctx: &mut WalkCtx<'_>,
) {
    if depth >= MAX_DEPTH || *ctx.truncated || still_open(ctx.closed).is_err() {
        return;
    }
    let Ok(entries) = dir.read_dir(".") else {
        return;
    };
    let mut names = Vec::new();
    for entry in entries {
        if still_open(ctx.closed).is_err() {
            return;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if let Some(text) = name.to_str() {
            names.push((text.to_owned(), kind.is_dir(), kind.is_file()));
        }
    }
    names.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    for (name, is_dir, is_file) in names {
        if *ctx.truncated || still_open(ctx.closed).is_err() {
            return;
        }
        if is_dir && name == SKIPPED {
            continue;
        }
        let child_root = rel_from_root.join(&name);
        if is_ignored(ignores, &child_root, is_dir) {
            continue;
        }
        let child_inside = rel_from_inside.join(&name);
        if is_dir {
            let Ok(subdir) = dir.open_dir(&name) else {
                continue;
            };
            let pushed = load_ignore_file(&subdir, Path::new(".gitignore"), &child_root);
            let added = pushed.is_some();
            if let Some(gi) = pushed {
                ignores.push(gi);
            }
            walk_dir(&subdir, &child_root, &child_inside, ignores, depth + 1, ctx);
            if added {
                ignores.pop();
            }
        } else if is_file {
            let Some(shown) = child_inside.to_str() else {
                continue;
            };
            if ctx.glob.is_some_and(|glob| !glob.is_match(shown)) {
                continue;
            }
            if ctx.max_files.is_some_and(|cap| ctx.out.len() >= cap) {
                *ctx.truncated = true;
                return;
            }
            ctx.out
                .push((shown.to_owned(), ctx.inside.join(&child_inside)));
        }
    }
}

/// Evaluates nested `.gitignore` matchers innermost-first so deeper whitelist
/// rules override outer ignores cleanly.
fn is_ignored(ignores: &[Gitignore], rel_from_root: &Path, is_dir: bool) -> bool {
    for matcher in ignores.iter().rev() {
        match matcher.matched(rel_from_root, is_dir) {
            ignore::Match::Ignore(_) => return true,
            ignore::Match::Whitelist(_) => return false,
            ignore::Match::None => {}
        }
    }
    false
}

/// Reads a workspace-local ignore file through `dir` without following symlinks.
fn load_ignore_file(dir: &Dir, file_name: &Path, base: &Path) -> Option<Gitignore> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    let file = dir.open_with(file_name, &opts).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let _read = file.take(MAX_IGNORE_BYTES).read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let mut builder = GitignoreBuilder::new(base);
    for line in text.lines() {
        let _ignored = builder.add_line(None, line);
    }
    builder.build().ok()
}
