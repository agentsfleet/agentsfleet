//! The host-side mirror of one repository: a bare repository fetched over
//! HTTPS, the token riding an in-memory header that no config file ever
//! holds.

use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gix::protocol::handshake::Ref;
use gix::refs::transaction::PreviousValue;
use gix::remote::Direction;
use gix::remote::fetch::{Shallow, Status, Tags};

use crate::error::Result;

/// What the git library fails with, boxed: its calls fail with many types,
/// and the supervisor only reports which step failed and why.
pub(crate) type GitError = Box<dyn std::error::Error + Send + Sync>;
/// The one alias this module's fallible steps spell.
pub(crate) type GitResult<T> = std::result::Result<T, GitError>;

/// The remote every mirror fetches from, and every working copy names.
pub(super) const ORIGIN: &str = "origin";
/// Keep mirror branches under the same remote-tracking namespace as working copies.
pub(super) const ORIGIN_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";
/// The configuration key an extra request header is set under.
const EXTRA_HEADER: &str = "http.extraHeader";
/// File present in a bare mirror or git dir when cloned shallow.
pub(super) const SHALLOW_FILE: &str = "shallow";

/// What bringing a mirror up to date found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    /// The mirror did not exist, so the repository was fetched whole.
    Cloned,
    /// New objects arrived.
    Updated,
    /// Nothing new: the mirror already held every object.
    Unchanged,
}

impl Fetched {
    /// How it reads in a log line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cloned => "cloned",
            Self::Updated => "updated",
            Self::Unchanged => "unchanged",
        }
    }
}

/// Brings the bare mirror at `mirror` up to date with `url`, presenting
/// `header` with every request. When `shallow_branch` is set, fetches only
/// that branch at depth 1 (with full trees and blobs so offline guest `git`
/// commands work cleanly). A mirror that will not open is replaced; one that
/// opens but will not fetch is kept, so an outage does not cost the cache.
pub(super) fn fetch(
    url: &str,
    mirror: &Path,
    header: &str,
    shallow_branch: Option<&str>,
    stop: &AtomicBool,
) -> GitResult<Fetched> {
    let options = || isolated(header);
    if mirror.exists() {
        let is_shallow = mirror.join(SHALLOW_FILE).exists();
        if is_shallow && shallow_branch.is_none() {
            // A full multi-branch/tag checkout cannot rely on a single-branch
            // shallow mirror; replace it cleanly with a full clone.
            fs::remove_dir_all(mirror)?;
        } else {
            match gix::open_opts(mirror, options()) {
                Ok(repository) if remote_matches(&repository, url) => {
                    return update(&repository, shallow_branch, is_shallow, stop);
                }
                Ok(_) | Err(_) => fs::remove_dir_all(mirror)?,
            }
        }
    }
    clone_fresh(url, mirror, header, shallow_branch, stop)
}

fn clone_fresh(
    url: &str,
    mirror: &Path,
    header: &str,
    shallow_branch: Option<&str>,
    stop: &AtomicBool,
) -> GitResult<Fetched> {
    // Clone into a sibling temp directory and swap atomically so an aborted
    // initial fetch never leaves a half-populated bare mirror at `mirror`.
    mirror.parent().map(fs::create_dir_all).transpose()?;
    let staging = staging_path(mirror);
    let _cleanup = fs::remove_dir_all(&staging);
    let result = (|| -> GitResult<()> {
        let (spec, tags, shallow) = shallow_branch.map_or_else(
            || (ORIGIN_REFSPEC.to_owned(), Tags::All, Shallow::NoChange),
            |branch| {
                (
                    branch_refspec(branch),
                    Tags::None,
                    Shallow::DepthAtRemote(NonZeroU32::MIN),
                )
            },
        );
        let mut prepare = gix::clone::PrepareFetch::new(
            url,
            &staging,
            gix::create::Kind::Bare,
            gix::create::Options::default(),
            isolated(header),
        )?
        .configure_remote(move |remote| {
            Ok(remote
                .with_refspecs([spec.as_str()], Direction::Fetch)?
                .with_fetch_tags(tags))
        })
        .with_shallow(shallow);
        let (repository, outcome) = prepare.fetch_only(gix::progress::Discard, stop)?;
        preserve_detached_head(&repository, &outcome)?;
        drop(repository);
        fs::rename(&staging, mirror)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _removed = fs::remove_dir_all(&staging);
        return Err(error);
    }
    Ok(Fetched::Cloned)
}

fn staging_path(mirror: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = mirror
        .file_name()
        .map_or_else(|| "mirror".to_owned(), |n| n.to_string_lossy().into_owned());
    mirror.with_file_name(format!("{name}.tmp-{}-{seq}", std::process::id()))
}

/// Refspec mapping one remote branch into `refs/remotes/origin/<branch>`.
fn branch_refspec(branch: &str) -> String {
    format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")
}

/// A detached advertised HEAD is not a declared default branch. Preserve that
/// fact rather than accepting the clone library's branch guess.
fn preserve_detached_head(
    repository: &gix::Repository,
    outcome: &gix::remote::fetch::Outcome,
) -> Result<(), gix::Error> {
    let detached = outcome
        .ref_map
        .remote_refs
        .iter()
        .find_map(|reference| match reference {
            Ref::Direct {
                full_ref_name,
                object,
            } if full_ref_name == "HEAD" => Some(*object),
            Ref::Peeled { .. } | Ref::Direct { .. } | Ref::Symbolic { .. } | Ref::Unborn { .. } => {
                None
            }
        });
    detached
        .map(|object| {
            repository.reference(
                "HEAD",
                object,
                PreviousValue::Any,
                "preserve the advertised detached HEAD",
            )
        })
        .transpose()
        .map(|_| ())
}

/// Whether `repository`'s `origin` fetch URL matches `url`. When a workspace's
/// connector rotates its git origin URL, the cached mirror must be replaced
/// instead of sending the new host's authorization header to the old URL.
fn remote_matches(repository: &gix::Repository, url: &str) -> bool {
    let Ok(mut expected) = gix::url::parse(url) else {
        return false;
    };
    if expected.scheme == gix::url::Scheme::File {
        canonicalize_file_url(&mut expected);
    }
    repository
        .find_remote(ORIGIN)
        .ok()
        .and_then(|remote| remote.url(Direction::Fetch).map(ToOwned::to_owned))
        .is_some_and(|existing| {
            existing.scheme == expected.scheme
                && existing.user() == expected.user()
                && existing.host() == expected.host()
                && existing.port == expected.port
                && existing.path == expected.path
        })
}

/// Canonicalizes a `file://` URL's path the same way `gix::clone::PrepareFetch`
/// does, falling back to canonicalizing the nearest existing ancestor when the
/// remote directory itself has been moved away.
fn canonicalize_file_url(url: &mut gix::Url) {
    let Ok(path_str) = std::str::from_utf8(url.path.as_ref()) else {
        return;
    };
    let mut probe = Path::new(path_str);
    let mut suffix = Vec::new();
    while !probe.exists() {
        let Some(name) = probe.file_name() else {
            return;
        };
        suffix.push(name.to_owned());
        let Some(parent) = probe.parent() else {
            return;
        };
        probe = parent;
    }
    let Ok(mut resolved) = fs::canonicalize(probe) else {
        return;
    };
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    if let Some(text) = resolved.to_str() {
        url.path = text.into();
    }
}

/// Fetches what `repository`'s origin has that it lacks.
fn update(
    repository: &gix::Repository,
    shallow_branch: Option<&str>,
    is_shallow: bool,
    stop: &AtomicBool,
) -> GitResult<Fetched> {
    let remote = repository.find_remote(ORIGIN)?;
    let (remote, shallow) = match shallow_branch {
        Some(branch) => {
            let spec = branch_refspec(branch);
            let remote = remote
                .with_refspecs([spec.as_str()], Direction::Fetch)?
                .with_fetch_tags(Tags::None);
            let shallow = if is_shallow {
                Shallow::DepthAtRemote(NonZeroU32::MIN)
            } else {
                Shallow::NoChange
            };
            (remote, shallow)
        }
        None => (remote, Shallow::NoChange),
    };
    let outcome = remote
        .connect(Direction::Fetch)?
        .prepare_fetch(
            gix::progress::Discard,
            gix::remote::ref_map::Options::default(),
        )?
        .with_shallow(shallow)
        .receive(gix::progress::Discard, stop)?;
    Ok(match outcome.status {
        Status::NoPackReceived { .. } => Fetched::Unchanged,
        Status::Change { .. } => Fetched::Updated,
    })
}

/// Opening options that read no configuration from this host, so no system
/// or user setting and no credential helper takes part, with `header` set in
/// memory only and terminal credential prompts disabled.
fn isolated(header: &str) -> gix::open::Options {
    gix::open::Options::isolated().config_overrides([
        format!("{EXTRA_HEADER}={header}"),
        "gitoxide.credentials.terminalPrompt=false".to_owned(),
        "http.followRedirects=false".to_owned(),
        "http.lowSpeedLimit=1024".to_owned(),
        "http.lowSpeedTime=30".to_owned(),
    ])
}
