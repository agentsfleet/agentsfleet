//! A cgroup's flat-keyed files: `cgroup.events`, `memory.events` and
//! `pids.events`, each one `key count` line per key
//! (<https://docs.kernel.org/admin-guide/cgroup-v2.html>, "Flat keyed").

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt as _;

/// Room for the whole of any flat-keyed cgroup events file (Linux 6.x `memory.events`
/// can grow past 256 bytes with large counters and newer keys).
const EVENTS_MAX_BYTES: usize = 1024;

/// The count beside `key` in the flat-keyed file held open as `events`, read
/// whole from its start: the kernel renders it afresh on each read there.
///
/// None when no line is `key` and a count: `max` is never read from
/// `max.imposed`, nor `oom_kill` from `oom_group_kill`.
///
/// # Errors
/// The file could not be read, exceeded [`EVENTS_MAX_BYTES`] (truncated), or
/// was not valid UTF-8.
pub fn event_count(events: &File, key: &str) -> io::Result<Option<u64>> {
    let mut buffer = [0; EVENTS_MAX_BYTES];
    let read = loop {
        match events.read_at(&mut buffer, 0) {
            Ok(count) => break count,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    };
    if read == buffer.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cgroup events file exceeded buffer limit",
        ));
    }
    let rendered = std::str::from_utf8(buffer.get(..read).unwrap_or_default())
        .map_err(|source| io::Error::new(io::ErrorKind::InvalidData, source))?;
    Ok(rendered
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(' ')?.parse().ok()))
}

#[cfg(test)]
mod tests;
