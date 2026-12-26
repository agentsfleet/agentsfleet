//! Per-process cgroup v2 sub-cgroups: isolation, `cgroup.kill` teardown, and
//! recursive `populated` checks.
//!
//! Each spawned guest command lives inside its own `proc-<id>` directory beneath
//! `/sys/fs/cgroup/tenant`. Writing `1` to `cgroup.kill` terminates every process
//! in that sub-cgroup, including `setsid` and double-forked grandchildren, and
//! polling `cgroup.events` (`populated 0`) proves the subtree empty before
//! removing the directory.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt as _;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use backon::{BlockingRetryable as _, ConstantBuilder};

use crate::error::{Result, cgroup, cgroup_unreadable, cgroup_unsettled};
use crate::events::event_count;
use crate::{CGROUP_EVENTS, CGROUP_KILL, CGROUP_PROCS, POPULATED_KEY};

/// Value written to `cgroup.kill` to end every process in the subtree.
const KILL_ALL: &str = "1";
/// State name reported when a killed sub-cgroup never drained to empty.
const EMPTY_STATE: &str = "empty";
/// Poll interval while waiting for `cgroup.events` to reach `populated 0`.
// limit: RN22
const DRAIN_POLL: Duration = Duration::from_millis(5);
/// Bounded poll budget (2 seconds total) so an uninterruptible task never stalls
/// teardown forever.
// limit: RN22
const DRAIN_TRIES: usize = 400;
/// Brief retry budget for `rmdir` after `populated 0` in case kernel release
/// lags by one scheduler tick.
// limit: RN22
const RMDIR_TRIES: usize = 40;

/// Reads the recursive `populated` key from an open `cgroup.events` file.
///
/// Returns `Ok(Some(true))` when any process lives in the cgroup or its
/// descendants, `Ok(Some(false))` when empty, and `Ok(None)` when the file
/// contains no `populated` line.
///
/// # Errors
/// Propagates underlying read errors on the descriptor.
pub fn is_populated(events: &File) -> io::Result<Option<bool>> {
    Ok(event_count(events, POPULATED_KEY)?.map(|count| count > 0))
}

/// One per-process cgroup v2 directory with its control files held open.
#[derive(Debug)]
pub struct SubCgroup {
    dir: PathBuf,
    name: String,
    procs: File,
    events: File,
    kill: File,
}

impl SubCgroup {
    /// Creates `parent/<name>` and opens `cgroup.procs`, `cgroup.events`, and
    /// `cgroup.kill` under the caller's current credentials.
    ///
    /// # Errors
    /// `name` is not a single normal path component, directory creation failed,
    /// or any required control file could not be opened.
    pub fn create(parent: &Path, name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        if !is_single_component(&name) {
            return Err(cgroup("subcgroup")(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sub-cgroup name must be a single path component",
            )));
        }
        let dir = parent.join(&name);
        fs::create_dir(&dir).map_err(cgroup("subcgroup"))?;
        match Self::opened(dir.clone(), name) {
            Ok(sub) => Ok(sub),
            Err(failure) => {
                let _ignored = fs::remove_dir(&dir);
                Err(failure)
            }
        }
    }

    /// Opens an existing sub-cgroup directory's control files.
    ///
    /// # Errors
    /// Any of `cgroup.procs`, `cgroup.events`, or `cgroup.kill` could not be opened.
    pub fn opened(dir: PathBuf, name: impl Into<String>) -> Result<Self> {
        let procs = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join(CGROUP_PROCS))
            .map_err(cgroup(CGROUP_PROCS))?;
        let events =
            File::open(dir.join(CGROUP_EVENTS)).map_err(cgroup_unreadable(CGROUP_EVENTS))?;
        let kill = OpenOptions::new()
            .write(true)
            .open(dir.join(CGROUP_KILL))
            .map_err(cgroup(CGROUP_KILL))?;
        Ok(Self {
            dir,
            name: name.into(),
            procs,
            events,
            kill,
        })
    }

    /// Directory name (for example `proc-1`).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Held `cgroup.procs` handle for async-signal-safe `write(0)` in `pre_exec`.
    #[must_use]
    pub const fn procs(&self) -> &File {
        &self.procs
    }

    /// Whether any process still lives in this sub-cgroup or its descendants.
    ///
    /// # Errors
    /// `cgroup.events` could not be read or lacked a `populated` key.
    pub fn is_populated(&self) -> Result<bool> {
        is_populated(&self.events)
            .map_err(cgroup_unreadable(CGROUP_EVENTS))?
            .ok_or_else(|| {
                cgroup_unreadable(CGROUP_EVENTS)(io::Error::from(io::ErrorKind::InvalidData))
            })
    }

    /// Writes `1` to `cgroup.kill` and waits until `cgroup.events` reports
    /// `populated 0`. Blocks; invoke off async runtime worker threads.
    ///
    /// # Errors
    /// Writing `cgroup.kill` failed, reading `cgroup.events` failed, or the
    /// sub-cgroup stayed populated past the bounded drain budget.
    pub fn kill_and_wait(&self) -> Result<()> {
        self.kill
            .write_all_at(KILL_ALL.as_bytes(), 0)
            .map_err(cgroup(CGROUP_KILL))?;
        self.wait_empty()
    }

    /// Polls `cgroup.events` until `populated` reaches `0`.
    ///
    /// # Errors
    /// Reading `cgroup.events` failed or the subtree stayed populated past the
    /// bounded wait budget.
    pub fn wait_empty(&self) -> Result<()> {
        let drained = || match self.is_populated() {
            Ok(false) => Ok(()),
            Ok(true) => Err(None),
            Err(failed) => Err(Some(failed)),
        };
        drained
            .retry(
                ConstantBuilder::default()
                    .with_delay(DRAIN_POLL)
                    .with_max_times(DRAIN_TRIES),
            )
            .sleep(std::thread::sleep)
            .when(Option::is_none)
            .call()
            .map_err(|failed| failed.unwrap_or_else(|| cgroup_unsettled(&self.dir, EMPTY_STATE)))
    }

    /// Drops held control descriptors and removes the empty sub-cgroup directory.
    ///
    /// # Errors
    /// Removing the directory failed with an error other than `NotFound`.
    pub fn remove(self) -> Result<()> {
        let dir = self.dir;
        drop(self.procs);
        drop(self.events);
        drop(self.kill);
        remove_dir_retry(&dir)
    }
}

/// Whether `name` is a single normal path component without separators or NUL.
fn is_single_component(name: &str) -> bool {
    if name.is_empty() || name.contains('\0') {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
}

/// Removes an empty cgroup directory, retrying briefly on `EBUSY` while kernel
/// accounting finishes releasing references.
fn remove_dir_retry(dir: &Path) -> Result<()> {
    let attempt = || match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::ResourceBusy => Err((true, err)),
        Err(err) => Err((false, err)),
    };
    attempt
        .retry(
            ConstantBuilder::default()
                .with_delay(DRAIN_POLL)
                .with_max_times(RMDIR_TRIES),
        )
        .sleep(std::thread::sleep)
        .when(|(retryable, _)| *retryable)
        .call()
        .map_err(|(_, err)| cgroup("subcgroup")(err))
}

#[cfg(test)]
mod tests;
