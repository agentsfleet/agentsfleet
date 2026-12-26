//! What a workspace's checkout would publish: the tree it makes over the pull
//! request's own, and each file that differs.
//!
//! ```text
//!   the pull request's tree ─► its submodules ─► each still an empty folder?
//!                          ─► what the fleet staged over it
//!   every file as it lies  ─► a tree ─► the paths whose bytes really changed
//!   those paths alone      ─► a tree by the repository's line-end rules
//!                          ─► its changed files ─► their contents
//! ```
//!
//! The first tree is made with no attribute read, so it names only paths whose
//! bytes changed. A repository may hold files its own line-end rules would
//! write another way; adding every path by those rules would publish files the
//! fleet never touched.

mod changes;
mod git;

use std::collections::BTreeSet;

use af_wire::durable_task::DurableTaskFileChange;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use afr_guest_client::GuestAgent;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use guffbolt::ToolOutput;
use tokio_util::sync::CancellationToken;

use self::changes::{Change, Kind};
use self::git::{Bound, Checkout, Index};
use super::refusal::Refusal;

/// The empty tree, whose identifier every Git knows without holding it: read
/// for attributes, it has none.
const NO_ATTRIBUTES: &str = "--attr-source=4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// A changed file takes at most four times the bytes in Git's list that it
/// takes in the message, so a longer list is a change no message carries.
const CHANGES: Bound = Bound {
    bytes: MESSAGE_BYTES_MAX * 4,
    past: |bytes| Refusal::TooLarge {
        bytes: bytes / 4,
        largest: None,
    },
};
/// The runner's memory forces this: the list of folders is held whole while it
/// is read, and one host reads for many tasks at once. 128 MiB lists about two
/// million folders.
const FOLDERS: Bound = Bound {
    bytes: MESSAGE_BYTES_MAX * 4,
    past: |_bytes| Refusal::TooManyFolders,
};

/// The tree a workspace makes, and every file it changes to make it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Candidate {
    pub(super) tested_tree: String,
    pub(super) changes: Vec<DurableTaskFileChange>,
}

/// Reads what the checkout in folder `repository` changes over the tree
/// `base`, running Git in the sandbox `agent` serves until `stop`.
///
/// # Errors
/// What the fleet reads: the file a publication cannot carry, or why the
/// checkout could not be read.
pub(super) async fn candidate(
    agent: &dyn GuestAgent,
    repository: &str,
    base: &str,
    stop: &CancellationToken,
) -> Result<Candidate, ToolOutput> {
    let checkout = Checkout {
        agent,
        repository,
        stop,
    };
    checkout.open().await?;
    let read = checkout.candidate(base).await;
    // The next reading clears what a failure here leaves.
    if checkout.clear().await.is_err() {
        let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
        tracing::warn!(event = "publication_scratch_remove_failed", error_code);
    }
    read
}

impl Checkout<'_> {
    async fn candidate(&self, base: &str) -> Result<Candidate, ToolOutput> {
        let submodules = self.empty_submodules(base).await?;
        let staged = self.staged(base, &submodules).await?;
        let touched = self.touched(base, &staged).await?;
        let (tested_tree, changes) = self.by_the_rules(base, touched).await?;
        changes::publishable(&changes)?;
        let changes = self.with_contents(changes).await?;
        Ok(Candidate {
            tested_tree,
            changes,
        })
    }

    /// `base`'s submodules, refusing one that holds anything. It has an index
    /// and settings of its own, so only an empty folder proves it unchanged
    /// without opening them; Git itself would open them on the way through
    /// `add`.
    async fn empty_submodules(&self, base: &str) -> Result<BTreeSet<String>, ToolOutput> {
        let folders = self
            .ask(
                Index::Ours,
                &["ls-tree", "-r", "-d", "-z", "--full-tree", base],
                Vec::new(),
                FOLDERS,
            )
            .await?;
        let submodules = changes::submodules(&folders)?;
        for path in &submodules {
            if !self.is_empty_folder(path).await? {
                return Err(Refusal::Submodule(path.clone()).into());
            }
        }
        Ok(submodules)
    }

    /// What the fleet staged over `base`: a submodule it moved is refused, and
    /// a file it staged although ignored is published like any other.
    async fn staged(
        &self,
        base: &str,
        submodules: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, ToolOutput> {
        let args = [
            "diff-index",
            "--cached",
            "--raw",
            "-r",
            "-z",
            "--no-renames",
            "--ita-visible-in-index",
            base,
            "--",
        ];
        let staged = self.ask(Index::Staged, &args, Vec::new(), CHANGES).await?;
        let staged = changes::changes(&staged)?;
        changes::without_submodules(&staged, submodules)?;
        Ok(staged.into_iter().map(|change| change.path).collect())
    }

    /// Every path whose bytes differ from `base`'s, and every one in `staged`.
    async fn touched(
        &self,
        base: &str,
        staged: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, ToolOutput> {
        self.git(&["read-tree", base]).await?;
        self.git(&[NO_ATTRIBUTES, "add", "--all", "--", "."])
            .await?;
        let (_tree, edited) = self.compared(base).await?;
        self.nothing_left_out(staged, &edited).await?;
        // A path of one kind on both sides may differ only in the line ends the
        // repository's own rules gave it on checkout. The tree made by those
        // rules says whether it changed, and that change is refused there.
        let another_kind = edited.iter().filter(|change| change.before != change.after);
        changes::publishable(&another_kind.cloned().collect::<Vec<_>>())?;
        let edited = edited.into_iter().map(|change| change.path);
        Ok(edited.chain(staged.iter().cloned()).collect())
    }

    /// The tree `base` becomes once `touched` alone is added by the
    /// repository's own attributes, and what that changes.
    async fn by_the_rules(
        &self,
        base: &str,
        touched: BTreeSet<String>,
    ) -> Result<(String, Vec<Change>), ToolOutput> {
        let mut list = Vec::new();
        for path in touched {
            list.extend_from_slice(path.as_bytes());
            list.push(0);
        }
        self.git(&["read-tree", base]).await?;
        let add = [
            "update-index",
            "--add",
            "--remove",
            "--replace",
            "-z",
            "--stdin",
        ];
        self.ask(Index::Ours, &add, list, CHANGES).await?;
        self.compared(base).await
    }

    /// Our index as a tree, and what it changes over `base`.
    async fn compared(&self, base: &str) -> Result<(String, Vec<Change>), ToolOutput> {
        let tree = self.git(&["write-tree"]).await?;
        let tree = String::from_utf8_lossy(&tree).trim().to_owned();
        let args = [
            "diff-tree",
            "--raw",
            "-r",
            "-z",
            "--no-renames",
            base,
            &tree,
        ];
        let changes = self.ask(Index::Ours, &args, Vec::new(), CHANGES).await?;
        Ok((tree, changes::changes(&changes)?))
    }

    /// Refuses a deletion the checkout's own index does not show: a sparse
    /// checkout leaves files out, and publishing it would delete them all.
    async fn nothing_left_out(
        &self,
        staged: &BTreeSet<String>,
        changes: &[Change],
    ) -> Result<(), ToolOutput> {
        let unstaged: Vec<&str> = changes
            .iter()
            .filter(|change| change.after == Kind::Absent && !staged.contains(&change.path))
            .map(|change| change.path.as_str())
            .collect();
        if unstaged.is_empty() {
            return Ok(());
        }
        let args = [
            "diff-files",
            "--name-only",
            "-z",
            "--diff-filter=D",
            "--ignore-submodules=all",
        ];
        let deleted = self.ask(Index::Staged, &args, Vec::new(), CHANGES).await?;
        let deleted = changes::paths(&deleted)?;
        let hidden = unstaged.into_iter().find(|path| !deleted.contains(*path));
        hidden.map_or(Ok(()), |path| Err(Refusal::LeftOut(path.to_owned()).into()))
    }

    /// Refuses files longer than one runner message once encoded, a third longer
    /// as base64, before any of their bytes are read.
    async fn fits(&self, changes: &[Change], objects: &[&str]) -> Result<(), ToolOutput> {
        let list = objects.join("\n").into_bytes();
        let args = ["cat-file", "--batch-check"];
        let answer = self.ask(Index::Ours, &args, list, CHANGES).await?;
        let sizes = changes::sizes(&answer, objects)?;
        let bytes = sizes
            .iter()
            .fold(0_usize, |sum, size| sum.saturating_add(*size))
            .div_ceil(3)
            .saturating_mul(4);
        if bytes <= MESSAGE_BYTES_MAX {
            return Ok(());
        }
        let kept = changes.iter().filter(|change| change.after != Kind::Absent);
        let largest = kept
            .zip(sizes)
            .max_by_key(|(_change, size)| *size)
            .map(|(change, size)| (change.path.clone(), size));
        Err(Refusal::TooLarge { bytes, largest }.into())
    }

    /// Each change with its new contents, read from the tree just made.
    async fn with_contents(
        &self,
        changes: Vec<Change>,
    ) -> Result<Vec<DurableTaskFileChange>, ToolOutput> {
        let kept: Vec<&str> = changes
            .iter()
            .filter(|change| change.after != Kind::Absent)
            .map(|change| change.object.as_str())
            .collect();
        self.fits(&changes, &kept).await?;
        let list = kept.join("\n").into_bytes();
        let answer = self
            .ask(Index::Ours, &["cat-file", "--batch"], list, CHANGES)
            .await?;
        let mut contents = changes::contents(&answer, &kept)?.into_iter();
        Ok(changes
            .iter()
            .map(|change| DurableTaskFileChange {
                path: change.path.clone(),
                contents: (change.after != Kind::Absent)
                    .then(|| contents.next())
                    .flatten()
                    .map(|bytes| BASE64_STANDARD.encode(bytes)),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests;
