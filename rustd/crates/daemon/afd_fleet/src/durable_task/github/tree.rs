//! Reproduce supported changes as unreachable objects before advancing any ref.
//!
//! Each folder the change touches is read once, a level at a time, and text
//! travels inside the one request that makes the tree: a change of many files
//! costs GitHub a few requests, not a few for each file.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    BoundPr,
    http::{Session, path},
    types::{Commit, Object},
};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_wire::durable_task::{DurableTaskEffectInput, DurableTaskFileChange};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

/// Requests one publication has open at a time. GitHub refuses the 101st of an
/// installation, so ten leave room for the fleets that share it.
// not a limit: concurrency pace for GitHub object writes; every file still uploads
const AT_ONCE: usize = 10;
/// The modes a publication meets: a folder on the way, a file at its end.
const FOLDER: &str = "040000";
const FILE: &str = "100644";

#[derive(Deserialize)]
struct Tree {
    tree: Vec<Entry>,
    truncated: bool,
}
#[derive(Deserialize)]
struct Entry {
    path: String,
    mode: String,
    sha: String,
}

/// One repository's objects as this session reads and writes them.
struct Objects<'a> {
    session: &'a Session<'a>,
    owner: &'a str,
    name: &'a str,
}

/// The entries of each folder a change touches, by the folder's path; the
/// root's is empty, and a folder the base does not hold is absent.
type Folders<'a> = BTreeMap<&'a str, BTreeMap<String, Entry>>;
/// One of those folders.
type Listed<'a> = (&'a str, BTreeMap<String, Entry>);

pub(super) async fn reproduce(
    session: &Session<'_>,
    target: &BoundPr,
    input: &garde::Valid<DurableTaskEffectInput>,
) -> Result<()> {
    let (owner, name) = target
        .repository
        .split_once('/')
        .ok_or(DurableTaskRefusal::InvalidTarget)?;
    let objects = Objects {
        session,
        owner,
        name,
    };
    distinct(&input.changes)?;
    let commit: Commit = session
        .get(&objects.path("commits", Some(&input.expected_head))?)
        .await?;
    if commit.sha != input.expected_head {
        return Err(DurableTaskRefusal::InvalidTarget.into());
    }
    let folders = objects.folders(&commit.tree.sha, &input.changes).await?;
    for change in &input.changes {
        ordinary(&folders, change)?;
    }
    let written: Vec<_> = input
        .changes
        .iter()
        .map(|change| objects.entry(change))
        .collect();
    let entries: Vec<Value> = together(written).await?;
    let tree: Object = session
        .post(
            &objects.path("trees", None)?,
            &json!({"base_tree":commit.tree.sha,"tree":entries}),
        )
        .await?;
    if tree.sha != input.tested_tree || tree.sha == commit.tree.sha {
        return Err(DurableTaskRefusal::TreeDiffers.into());
    }
    Ok(())
}

impl Objects<'_> {
    fn path(&self, kind: &str, id: Option<&str>) -> Result<String> {
        let whole = ["repos", self.owner, self.name, "git", kind];
        let parts: Vec<&str> = whole.into_iter().chain(id).collect();
        path(&parts)
    }

    /// Reads every folder on the way to `changes`, below the tree `root`.
    async fn folders<'a>(
        &self,
        root: &str,
        changes: &'a [DurableTaskFileChange],
    ) -> Result<Folders<'a>> {
        let wanted: BTreeSet<&str> = changes
            .iter()
            .flat_map(|change| above(&change.path))
            .collect();
        let mut read = Folders::new();
        let mut level = vec![("", root.to_owned())];
        while !level.is_empty() {
            let listed: Vec<_> = level
                .into_iter()
                .map(|(folder, tree)| self.list(folder, tree))
                .collect();
            let listed = together(listed).await?;
            level = below(&wanted, &listed)?;
            read.extend(listed);
        }
        Ok(read)
    }

    async fn list<'a>(&self, folder: &'a str, tree: String) -> Result<Listed<'a>> {
        let listing: Tree = self.session.get(&self.path("trees", Some(&tree))?).await?;
        if listing.truncated {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let entries = listing
            .tree
            .into_iter()
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        Ok((folder, entries))
    }

    /// `change` as the new tree names it. GitHub writes text it finds in the
    /// tree's own request. Bytes that are not text need a request of their
    /// own, and so does an empty file, which GitHub documents there alone.
    async fn entry(&self, change: &DurableTaskFileChange) -> Result<Value> {
        let path = &change.path;
        let Some(encoded) = &change.contents else {
            return Ok(json!({"path":path,"mode":FILE,"type":"blob","sha":null}));
        };
        let bytes = BASE64_STANDARD
            .decode(encoded)
            .map_err(|_invalid| DurableTaskRefusal::InvalidTarget)?;
        let text = String::from_utf8(bytes)
            .ok()
            .filter(|text| !text.is_empty() && !text.contains('\0'));
        if let Some(text) = text {
            return Ok(json!({"path":path,"mode":FILE,"type":"blob","content":text}));
        }
        let blob: Object = self
            .session
            .post(
                &self.path("blobs", None)?,
                &json!({"encoding":"base64","content":encoded}),
            )
            .await?;
        Ok(json!({"path":path,"mode":FILE,"type":"blob","sha":blob.sha}))
    }
}

/// Every answer of `requests`, in their order, [`AT_ONCE`] open at a time.
async fn together<T>(requests: Vec<impl Future<Output = Result<T>>>) -> Result<Vec<T>> {
    futures_util::stream::iter(requests)
        .buffered(AT_ONCE)
        .try_collect()
        .await
}

/// The folders `path` sits in, the root first.
fn above(path: &str) -> impl Iterator<Item = &str> {
    let nested = path
        .match_indices('/')
        .filter_map(|(at, _slash)| path.get(..at));
    std::iter::once("").chain(nested)
}

/// `path`'s folder, the root's being empty, and its name there.
fn placed(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The folders of `wanted` right below the ones just `listed`, each with its
/// tree. One the base does not hold is skipped with all below it; one that is
/// not a folder there cannot hold a change.
fn below<'a>(wanted: &BTreeSet<&'a str>, listed: &[Listed<'a>]) -> Result<Vec<(&'a str, String)>> {
    let listed: BTreeMap<&str, &BTreeMap<String, Entry>> = listed
        .iter()
        .map(|(folder, entries)| (*folder, entries))
        .collect();
    let mut next = Vec::new();
    for folder in wanted.iter().filter(|folder| !folder.is_empty()) {
        let (parent, name) = placed(folder);
        let Some(entry) = listed.get(parent).and_then(|entries| entries.get(name)) else {
            continue;
        };
        if entry.mode != FOLDER {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        next.push((*folder, entry.sha.clone()));
    }
    Ok(next)
}

/// Refuses a path named twice, and one named beneath another.
fn distinct(changes: &[DurableTaskFileChange]) -> Result<()> {
    let mut paths = BTreeSet::new();
    let repeated = !changes.iter().all(|change| paths.insert(&*change.path));
    let beneath = changes.iter().any(|change| {
        above(&change.path)
            .skip(1)
            .any(|folder| paths.contains(folder))
    });
    if repeated || beneath {
        return Err(DurableTaskRefusal::InvalidTarget.into());
    }
    Ok(())
}

/// Refuses a change over anything but an ordinary file, and the deletion of a
/// file the base does not hold.
fn ordinary(folders: &Folders<'_>, change: &DurableTaskFileChange) -> Result<()> {
    let (folder, name) = placed(&change.path);
    let held = folders.get(folder).and_then(|entries| entries.get(name));
    match held {
        Some(entry) if entry.mode == FILE => Ok(()),
        None if change.contents.is_some() => Ok(()),
        _unsupported => Err(DurableTaskRefusal::InvalidTarget.into()),
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
