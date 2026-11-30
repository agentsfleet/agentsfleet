//! A cgroup's flat-keyed files: `cgroup.events`, `memory.events` and
//! `pids.events`, each one `key count` line per key
//! (<https://docs.kernel.org/admin-guide/cgroup-v2.html>, "Flat keyed").

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt as _;

/// Room for the whole of any of them: `memory.events`, the longest, is six
/// short lines.
const EVENTS_MAX_BYTES: usize = 256;

/// The count beside `key` in the flat-keyed file held open as `events`, read
/// whole from its start: the kernel renders it afresh on each read there.
///
/// None when no line is `key` and a count: `max` is never read from
/// `max.imposed`, nor `oom_kill` from `oom_group_kill`.
///
/// # Errors
/// The file could not be read.
pub fn event_count(events: &File, key: &str) -> io::Result<Option<u64>> {
    let mut buffer = [0; EVENTS_MAX_BYTES];
    let read = events.read_at(&mut buffer, 0)?;
    Ok(std::str::from_utf8(buffer.get(..read).unwrap_or_default())
        .ok()
        .and_then(|rendered| {
            rendered
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix(' ')?.parse().ok())
        }))
}

#[cfg(test)]
mod tests;
