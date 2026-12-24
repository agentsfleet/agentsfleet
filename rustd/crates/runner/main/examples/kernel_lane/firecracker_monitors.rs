//! Finding a sandbox's monitor among the host's processes: what a Firecracker
//! trial reads to say that one runs, or that a sweep left none.

use std::fs;
use std::path::Path;

use libtest_mimic::Failed;

use crate::run::expect;

/// Where the kernel lists every process, each under its identifier.
const PROCESSES: &str = "/proc";
/// A process's arguments in its directory there, a NUL after each.
const ARGUMENTS: &str = "cmdline";

/// Every process started as sandbox `id`'s monitor, each as its process
/// identifier and its command line.
///
/// The jailer is started with the identifier as a whole argument, after
/// `--id`, and passes it the same way to the monitor it becomes. A program
/// that only names a path in the sandbox's directory, as the image's
/// formatter does, is not a monitor. No cgroup holds it for a sweep to kill,
/// and nothing waits for the kill a dropped build sends it, so it can still be
/// exiting when a trial looks.
pub(crate) fn monitors_of(id: &str) -> Result<Vec<(String, String)>, Failed> {
    let mut found = Vec::new();
    for entry in fs::read_dir(PROCESSES)?.flatten() {
        // A process that ended since the listing has no arguments left.
        let arguments = fs::read(entry.path().join(ARGUMENTS)).unwrap_or_default();
        let named = arguments
            .split(|byte| *byte == 0)
            .any(|argument| argument == id.as_bytes());
        if named {
            let pid = entry.file_name().to_string_lossy().into_owned();
            let command = String::from_utf8_lossy(&arguments).replace('\0', " ");
            found.push((pid, command));
        }
    }
    Ok(found)
}

/// What the cgroup leaf at `procs` lists while sandbox `id` runs: its monitor
/// alone, which [`monitors_of`] must find as well.
///
/// A scan that finds no monitor after a sweep proves nothing unless it finds
/// the monitor of a sandbox that runs.
pub(crate) fn running_monitor(procs: &Path, id: &str) -> Result<String, Failed> {
    let listed = fs::read_to_string(procs)?;
    let found = monitors_of(id)?;
    expect(
        found
            .iter()
            .map(|(pid, _command)| pid.as_str())
            .eq([listed.trim()]),
        format!("the monitor {listed:?} alone is given its identifier, got {found:?}"),
    )?;
    Ok(listed)
}
