//! The host programs the engine runs, and the one way it runs them.
//!
//! One step has no library a runner should link: formatting an ext4 image.
//! Attaching the toolbox to a loop device and mounting it run in-process
//! (`crate::toolbox::loop_device`), so no `mount` program starts for a run.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use af_core::error_code::{Coded as _, Logged};

use crate::error::{Result, program as failed};

/// Where Debian and Ubuntu install `mke2fs`.
pub const MKE2FS_PATH: &str = "/usr/sbin/mke2fs";

/// The name a failed `mke2fs` is reported under.
pub(crate) const MKE2FS: &str = "mke2fs";
/// The event a host program's start is logged under.
const EVENT_PROGRAM_STARTED: &str = "sandbox_host_program_started";
/// The event a host program that succeeded is logged under.
const EVENT_PROGRAM_COMPLETED: &str = "sandbox_host_program_completed";
/// The event a host program that failed is logged under.
const EVENT_PROGRAM_FAILED: &str = "sandbox_host_program_failed";
/// The file system every workspace disk is formatted with.
pub(crate) const EXT4: &str = "ext4";
/// The flag `mke2fs` takes a file-system type after.
const TYPE_FLAG: &str = "-t";
/// The sector every loop device is attached with, and so the smallest block
/// a file system on one may use: a page, which EROFS and ext4 both use. A
/// workspace disk's ext4 is formatted to it, since `mke2fs` would pick 1 KiB
/// for a small disk and the kernel would refuse to mount that.
pub(crate) const BLOCK_BYTES: u32 = 4096;

/// Where each host program lives.
#[derive(Debug, Clone)]
pub struct HostTools {
    /// The ext4 formatter.
    pub mke2fs: PathBuf,
}

impl HostTools {
    /// Formats `image` as a journal-free ext4 whose root `owner` may write.
    pub(crate) async fn format_ext4(&self, image: &Path, owner: (u32, u32)) -> Result<()> {
        run(MKE2FS, &self.mke2fs, format_arguments(image, owner)).await
    }
}

impl Default for HostTools {
    fn default() -> Self {
        Self {
            mke2fs: MKE2FS_PATH.into(),
        }
    }
}

/// Runs `path` with `args` to completion, refusing on a non-zero exit with the
/// tail of what it wrote to standard error.
///
/// The program is killed if the caller stops waiting: a cancelled run start
/// leaves no `mke2fs` running behind it.
pub(crate) async fn run<I, S>(name: &'static str, path: &Path, args: I) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let program = name;
    let event = EVENT_PROGRAM_STARTED;
    tracing::debug!(program, event);
    let output = tokio::process::Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await;
    let ran = match output {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(failed(name, output.status, tail(&output.stderr))),
        Err(error) => Err(error.into()),
    };
    match &ran {
        Ok(()) => {
            let event = EVENT_PROGRAM_COMPLETED;
            tracing::debug!(program, event);
        }
        Err(error) => {
            let Logged { error_code, reason } = error.logged();
            let event = EVENT_PROGRAM_FAILED;
            tracing::warn!(program, error_code, reason, event);
        }
    }
    ran
}

/// `mke2fs` for a quiet, journal-free ext4 whose root `owner` may write.
///
/// No journal: the disk outlives no crash, so a journal is writes for nothing.
pub(crate) fn format_arguments(image: &Path, owner: (u32, u32)) -> Vec<OsString> {
    let (user, group) = owner;
    let block = BLOCK_BYTES.to_string();
    [
        "-q",
        "-F",
        "-b",
        block.as_str(),
        TYPE_FLAG,
        EXT4,
        "-m",
        "0",
        "-O",
        "^has_journal",
        "-E",
    ]
    .into_iter()
    .map(OsString::from)
    .chain([
        format!("root_owner={user}:{group}").into(),
        image.as_os_str().to_owned(),
    ])
    .collect()
}

/// Maximum trailing bytes retained from a failed host program's stderr (64 KiB).
const TAIL_BYTES_MAX: usize = 64 * 1024;

/// `bytes` as text, capped to the last 64 KiB with trailing blank lines and
/// spaces dropped: the tail of what a host program wrote to standard error.
#[must_use]
pub fn tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(TAIL_BYTES_MAX);
    let slice = bytes.get(start..).unwrap_or(bytes);
    String::from_utf8_lossy(slice).trim_end().to_owned()
}

#[cfg(test)]
mod tests;
