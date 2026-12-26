//! The cgroup v2 freezer: stopping every process of a cgroup where it stands,
//! and letting it run on.
//!
//! The write is only a request; the kernel reports the whole subtree settled
//! through the `frozen` key of `cgroup.events`, and nothing is called frozen
//! before it says so
//! (<https://docs.kernel.org/admin-guide/cgroup-v2.html>, `cgroup.freeze`).
//!
//! Inside a microVM the in-VM agent freezes the guest's tenant leaf from
//! beside it, and keeps answering while tenant code is held. The agent acts
//! on files as the guest user, so a freezer holds both of its files open from
//! the start: the kernel checks a cgroup file's access when it is opened.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use backon::{BlockingRetryable as _, ConstantBuilder};

use crate::CGROUP_EVENTS;
use crate::error::{Result, cgroup, cgroup_unreadable, cgroup_unsettled};
use crate::events::event_count;

/// Writing `1` stops every process in the cgroup and its descendants; `0`
/// lets them run on.
const CGROUP_FREEZE: &str = "cgroup.freeze";
/// The `cgroup.events` key that reports the freeze.
const FROZEN_KEY: &str = "frozen";
/// What `cgroup.freeze` is written when stopped.
const FROZEN: &str = "1";
/// What `cgroup.freeze` is written when running.
const THAWED: &str = "0";
/// What `frozen` counts once every process is stopped.
const ALL_STOPPED: u64 = 1;
/// The stopped state's name, for a refusal that says it was never reached.
const FROZEN_STATE: &str = "frozen";
/// The running state's name, likewise.
const THAWED_STATE: &str = "thawed";
/// How often a freeze or thaw is checked for having settled.
// limit: RN22
const SETTLE_POLL: Duration = Duration::from_millis(5);
/// How many checks before the kernel is taken not to settle: one second's
/// worth, since a freeze waits only for every task to reach a stop point.
/// Kept: a task stuck in the kernel would otherwise block the freeze, and the worker, forever.
// limit: RN22
const SETTLE_TRIES: usize = 200;

/// Freezes and thaws one cgroup through its two files, held open.
#[derive(Debug)]
pub struct Freezer {
    /// The cgroup's directory, which an unsettled freeze or thaw names.
    dir: PathBuf,
    /// `cgroup.freeze`, open for writing.
    freeze: File,
    /// `cgroup.events`, open for reading.
    events: File,
}

impl Freezer {
    /// The freezer of the cgroup at `dir`, its `cgroup.freeze` and
    /// `cgroup.events` opened now under the caller's present credentials,
    /// which every later freeze and thaw goes through.
    ///
    /// # Errors
    /// Either file could not be opened.
    pub fn opened(dir: &Path) -> Result<Self> {
        let freeze = OpenOptions::new()
            .write(true)
            .open(dir.join(CGROUP_FREEZE))
            .map_err(cgroup(CGROUP_FREEZE))?;
        let events =
            File::open(dir.join(CGROUP_EVENTS)).map_err(cgroup_unreadable(CGROUP_EVENTS))?;
        Ok(Self {
            dir: dir.to_owned(),
            freeze,
            events,
        })
    }

    /// Stops every process in the cgroup, and returns once the kernel reports
    /// the whole tree stopped. Blocks: call it off an async runtime.
    ///
    /// # Errors
    /// The kernel refuses the write, `cgroup.events` cannot be read, or the
    /// tree has not settled within a second.
    pub fn freeze(&self) -> Result<()> {
        self.settle(Settled::Frozen)
    }

    /// Lets every process in the cgroup run on, and returns once the kernel
    /// reports none still stopped. Blocks: call it off an async runtime.
    ///
    /// # Errors
    /// As [`Freezer::freeze`].
    pub fn thaw(&self) -> Result<()> {
        self.settle(Settled::Thawed)
    }

    /// Whether the kernel reports the cgroup frozen.
    ///
    /// # Errors
    /// `cgroup.events` cannot be read, lacks a `frozen` key, or reports a value
    /// other than `0` or `1`.
    pub fn is_frozen(&self) -> Result<bool> {
        match event_count(&self.events, FROZEN_KEY).map_err(cgroup_unreadable(CGROUP_EVENTS))? {
            Some(ALL_STOPPED) => Ok(true),
            Some(0) => Ok(false),
            Some(_) | None => Err(cgroup_unreadable(CGROUP_EVENTS)(io::Error::from(
                io::ErrorKind::InvalidData,
            ))),
        }
    }

    /// Writes `wanted`'s value to `cgroup.freeze`, then waits for `frozen` to
    /// read it back. A read that fails ends the wait at once; only a state not
    /// yet reached is waited out.
    fn settle(&self, wanted: Settled) -> Result<()> {
        self.request(wanted.value())
            .map_err(cgroup(CGROUP_FREEZE))?;
        let stopped = wanted == Settled::Frozen;
        let reached = || match self.is_frozen() {
            Ok(frozen) if frozen == stopped => Ok(()),
            Ok(_pending) => Err(None),
            Err(failed) => Err(Some(failed)),
        };
        reached
            .retry(
                ConstantBuilder::default()
                    .with_delay(SETTLE_POLL)
                    .with_max_times(SETTLE_TRIES),
            )
            .sleep(std::thread::sleep)
            .when(Option::is_none)
            .call()
            .map_err(|failed| failed.unwrap_or_else(|| cgroup_unsettled(&self.dir, wanted.name())))
    }

    /// Writes `value` to `cgroup.freeze`, through the held file.
    fn request(&self, value: &str) -> io::Result<()> {
        self.freeze.write_all_at(value.as_bytes(), 0)
    }
}

/// The state a freeze or a thaw asks the cgroup to settle in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// Every process stopped.
    Frozen,
    /// Every process running.
    Thawed,
}

impl Settled {
    /// What `cgroup.freeze` is written, and `frozen` reads, in this state.
    const fn value(self) -> &'static str {
        match self {
            Self::Frozen => FROZEN,
            Self::Thawed => THAWED,
        }
    }

    /// The state's name, for the refusal that says it was never reached.
    const fn name(self) -> &'static str {
        match self {
            Self::Frozen => FROZEN_STATE,
            Self::Thawed => THAWED_STATE,
        }
    }
}

#[cfg(test)]
mod tests;
