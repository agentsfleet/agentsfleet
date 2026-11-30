//! The events one read of the group returns, as the kernel lays them out.
//!
//! ```text
//!   event    length, version, metadata length, mask, descriptor, process
//!   record   type, length, file system, handle [, name]   (one or two)
//! ```
//!
//! A change to an entry's content or attributes names its directory, its
//! name and its own inode; a name made, removed or moved names the directory
//! and the name; a change to a link count names the inode alone.

use std::ffi::{CStr, OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;

use super::handle::Handle;

/// The name an event on a directory itself carries.
pub(super) const ITSELF: &str = ".";

/// One event: what happened, and to what.
#[derive(Debug)]
pub(super) struct Event {
    pub(super) mask: u64,
    /// The directory and the name inside it; the directory itself as `.`.
    pub(super) named: Option<(Handle, OsString)>,
    /// The entry's own inode.
    pub(super) object: Option<Handle>,
}

/// Every event in `buffer`, one read's bytes; none when they are not what
/// this group's events look like.
pub(super) fn events(mut buffer: &[u8]) -> Option<Vec<Event>> {
    let mut events = Vec::new();
    while !buffer.is_empty() {
        let (event, rest) = event(buffer)?;
        events.push(event);
        buffer = rest;
    }
    Some(events)
}

/// The first event in `buffer`, and the bytes after it.
fn event(buffer: &[u8]) -> Option<(Event, &[u8])> {
    let (metadata, _): (libc::fanotify_event_metadata, _) = structure(buffer)?;
    let records_at = usize::from(metadata.metadata_len);
    if metadata.vers != libc::FANOTIFY_METADATA_VERSION
        || records_at < size_of::<libc::fanotify_event_metadata>()
    {
        return None;
    }
    let (whole, rest) = buffer.split_at_checked(usize::try_from(metadata.event_len).ok()?)?;
    let mut records = whole.get(records_at..)?;
    let mut event = Event {
        mask: metadata.mask,
        named: None,
        object: None,
    };
    while !records.is_empty() {
        records = event.record(records)?;
    }
    Some((event, rest))
}

impl Event {
    /// Reads the first record in `records`; the bytes after it.
    fn record<'a>(&mut self, records: &'a [u8]) -> Option<&'a [u8]> {
        let (header, _): (libc::fanotify_event_info_fid, _) = structure(records)?;
        let (record, rest) = records.split_at_checked(usize::from(header.hdr.len))?;
        let (_, body): (libc::fanotify_event_info_fid, _) = structure(record)?;
        let (handle, body): (libc::file_handle, _) = structure(body)?;
        let (opaque, name) = body.split_at_checked(usize::try_from(handle.handle_bytes).ok()?)?;
        let handle = Handle::new(handle.handle_type, opaque)?;
        match header.hdr.info_type {
            libc::FAN_EVENT_INFO_TYPE_DFID_NAME => {
                let name = CStr::from_bytes_until_nul(name).ok()?;
                self.named = Some((handle, OsStr::from_bytes(name.to_bytes()).to_owned()));
            }
            libc::FAN_EVENT_INFO_TYPE_DFID => self.named = Some((handle, OsString::from(ITSELF))),
            libc::FAN_EVENT_INFO_TYPE_FID => self.object = Some(handle),
            _unasked => return None,
        }
        Some(rest)
    }
}

/// One of the kernel's structures of integers, read from the start of
/// `from` as the kernel wrote it there, and the bytes after it.
trait Integers: Copy {}
impl Integers for libc::fanotify_event_metadata {}
impl Integers for libc::fanotify_event_info_fid {}
impl Integers for libc::file_handle {}

fn structure<T: Integers>(from: &[u8]) -> Option<(T, &[u8])> {
    let (head, rest) = from.split_at_checked(size_of::<T>())?;
    // SAFETY: `head` holds `size_of::<T>()` readable bytes, the read needs no
    // alignment, and every bit pattern is a value of a structure of
    // integers, which is all `Integers` names.
    Some((unsafe { head.as_ptr().cast::<T>().read_unaligned() }, rest))
}

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;
