//! A working copy made from a mirror, without touching the network: the
//! mirror's objects copied in, its branches recorded as `origin`'s, and the
//! base branch checked out.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use afr_tools::sandbox::{GIT_IDENTITY_EMAIL, GIT_IDENTITY_NAME};
use gix::bstr::ByteSlice as _;
use gix::refs::transaction::{Change, LogChange, PreviousValue, RefEdit, RefLog};
use gix::refs::{FullName, Target};

use super::fetch::{GitResult, ORIGIN, ORIGIN_REFSPEC, SHALLOW_FILE};

/// Where a repository keeps its objects, under its git directory.
const OBJECTS: &str = "objects";
/// Where `origin`'s branches are recorded, in the mirror and the working copy
/// alike. The mirror fetch explicitly maps every branch here, so each checkout
/// uses the fetched remote tip rather than the clone's initial local branch.
const ORIGIN_BRANCHES: &str = "refs/remotes/origin/";
/// Left out of the working copy: the clone writes it as a plain id and no
/// later fetch moves it, so it would name a stale commit.
const ORIGIN_HEAD: &str = "refs/remotes/origin/HEAD";
/// The working copy's own branches.
const LOCAL_BRANCHES: &str = "refs/heads/";
/// The tags the mirror fetched, copied as they are: a build that reads its
/// version from `git describe` finds them.
const TAGS: &str = "refs/tags/";
/// The reference naming what is checked out.
const HEAD: &str = "HEAD";
/// What every reference written here logs as its reason.
const REFLOG_MESSAGE: &str = "checked out from the runner's mirror";
/// The remote section a working copy's origin is configured under.
const REMOTE: &str = "remote";
/// The branch section a base branch's upstream is configured under.
const BRANCH: &str = "branch";
/// The keys of those sections the working copy sets.
const URL: &str = "url";
const FETCH: &str = "fetch";
const MERGE: &str = "merge";
/// The configuration file in a git directory.
const CONFIG: &str = "config";
/// The configuration keys the reference logs' committer is read from.
const COMMITTER_NAME: &str = "committer.name";
const COMMITTER_EMAIL: &str = "committer.email";

/// Result of checking out a working copy from the bare mirror.
pub(super) enum CheckedOut {
    /// Working copy landed and matches any expected head OID.
    Landed,
    /// The target branch tip moved away from the expected head OID.
    Moved,
}

/// Makes `destination` a working copy of `mirror` at `base`, whose origin is
/// `url`. A read binding names no base, so a `None` base checks out the
/// remote's default branch (`branch_of`). When `expected_head` is set, verifies
/// the branch tip on host before copying objects or writing the worktree.
pub(super) fn check_out(
    mirror: &Path,
    destination: &Path,
    url: &str,
    base: Option<&str>,
    expected_head: Option<gix::ObjectId>,
    stop: &AtomicBool,
) -> GitResult<CheckedOut> {
    let source = gix::open_opts(mirror, gix::open::Options::isolated())?;
    let base = branch_of(&source, base)?;
    if let Some(expected) = expected_head
        && branch_tip(&source, &base)? != expected
    {
        return Ok(CheckedOut::Moved);
    }
    fs::create_dir(destination)?;
    let repository = gix::ThreadSafeRepository::init_opts(
        destination,
        gix::create::Kind::WithWorktree,
        gix::create::Options::default(),
        gix::open::Options::isolated().config_overrides([
            format!("{COMMITTER_NAME}={GIT_IDENTITY_NAME}"),
            format!("{COMMITTER_EMAIL}={GIT_IDENTITY_EMAIL}"),
        ]),
    )?
    .to_thread_local();
    copy_tree(&mirror.join(OBJECTS), &repository.git_dir().join(OBJECTS))?;
    let shallow = mirror.join(SHALLOW_FILE);
    if shallow.exists() {
        fs::copy(&shallow, repository.git_dir().join(SHALLOW_FILE))?;
    }
    record_branches(&source, &repository, &base)?;
    configure_origin(&repository, url, &base)?;
    write_worktree(&repository, &base, stop)?;
    if let Some(expected) = expected_head
        && repository.head_id()?.detach() != expected
    {
        return Ok(CheckedOut::Moved);
    }
    Ok(CheckedOut::Landed)
}

/// Resolves the fetched `origin/<base>` tip in `source`.
fn branch_tip(source: &gix::Repository, base: &str) -> GitResult<gix::ObjectId> {
    let base_ref = format!("{ORIGIN_BRANCHES}{base}");
    let reference = source
        .try_find_reference(base_ref.as_str())?
        .ok_or_else(|| format!("the repository has no branch {base}"))?;
    reference
        .target()
        .try_id()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("the repository has no branch {base}").into())
}

/// `base`, or for a binding that names none, the branch the mirror's `HEAD`
/// names: the remote's default branch when the mirror was first cloned, which
/// is the one `git clone` would have checked out.
fn branch_of(source: &gix::Repository, base: Option<&str>) -> GitResult<String> {
    if let Some(base) = base {
        return Ok(base.to_owned());
    }
    let head = source
        .head_name()?
        .ok_or("the repository's HEAD names no branch")?;
    Ok(head.shorten().to_str()?.to_owned())
}

/// Records every branch the mirror fetched as `origin`'s and every tag it
/// holds, then `base` as the one local branch with `HEAD` pointing at it: one
/// transaction, so a failure leaves no half.
fn record_branches(
    source: &gix::Repository,
    repository: &gix::Repository,
    base: &str,
) -> GitResult<()> {
    let base_ref = format!("{ORIGIN_BRANCHES}{base}");
    let mut edits = Vec::new();
    let mut base_tip = None;
    for reference in source.references()?.prefixed(ORIGIN_BRANCHES)? {
        let reference = reference?;
        if reference.name().as_bstr() == ORIGIN_HEAD {
            continue;
        }
        let target = reference.target().into_owned();
        if reference.name().as_bstr() == base_ref.as_str() {
            base_tip = target.try_id().map(ToOwned::to_owned);
        }
        edits.push(update(reference.name().to_owned(), target));
    }
    for reference in source.references()?.prefixed(TAGS)? {
        let reference = reference?;
        edits.push(update(
            reference.name().to_owned(),
            reference.target().into_owned(),
        ));
    }
    let tip = base_tip.ok_or_else(|| format!("the repository has no branch {base}"))?;
    let local: FullName = format!("{LOCAL_BRANCHES}{base}").try_into()?;
    edits.push(update(local.clone(), Target::Object(tip)));
    edits.push(update(HEAD.try_into()?, Target::Symbolic(local)));
    repository.edit_references(edits)?;
    Ok(())
}

/// An edit setting `name` to `target`, whatever it held, logged as the
/// runner's checkout.
fn update(name: FullName, target: Target) -> RefEdit {
    RefEdit {
        change: Change::Update {
            log: LogChange {
                mode: RefLog::AndReference,
                force_create_reflog: false,
                message: REFLOG_MESSAGE.into(),
            },
            expected: PreviousValue::Any,
            new: target,
        },
        name,
        deref: false,
    }
}

/// Names `url` as `origin`, with no credential in it, and makes it `base`'s
/// upstream, so `git status` reads like any fresh clone's.
fn configure_origin(repository: &gix::Repository, url: &str, base: &str) -> GitResult<()> {
    let path = repository.git_dir().join(CONFIG);
    let mut config =
        gix::config::File::from_path_no_includes(path.clone(), gix::config::Source::Local)?;
    config.set_raw_value_by(REMOTE, Some(ORIGIN.into()), URL, url)?;
    config.set_raw_value_by(REMOTE, Some(ORIGIN.into()), FETCH, ORIGIN_REFSPEC)?;
    config.set_raw_value_by(BRANCH, Some(base.into()), REMOTE, ORIGIN)?;
    let merge = format!("{LOCAL_BRANCHES}{base}");
    config.set_raw_value_by(BRANCH, Some(base.into()), MERGE, merge.as_str())?;
    let mut file = fs::File::create(&path)?;
    config.write_to(&mut file)?;
    Ok(())
}

/// Writes `base`'s tree into the working directory and its index beside it.
fn write_worktree(repository: &gix::Repository, base: &str, stop: &AtomicBool) -> GitResult<()> {
    let workdir = repository
        .workdir()
        .ok_or("the working copy has no working directory")?;
    let tree = repository
        .find_reference(format!("{LOCAL_BRANCHES}{base}").as_str())?
        .peel_to_id()?
        .object()?
        .peel_to_tree()?
        .id;
    let mut index = repository.index_from_tree(&tree)?;
    let mut options =
        repository.checkout_options(gix::worktree::stack::state::attributes::Source::IdMapping)?;
    options.destination_is_initially_empty = true;
    gix::worktree::state::checkout(
        &mut index,
        workdir,
        repository.objects.clone().into_arc()?,
        &gix::progress::Discard,
        &gix::progress::Discard,
        stop,
        options,
    )?;
    index.write(gix::index::write::Options::default())?;
    Ok(())
}

/// Copies every file under `from` to the same place under `to`.
fn copy_tree(from: &Path, to: &Path) -> GitResult<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
