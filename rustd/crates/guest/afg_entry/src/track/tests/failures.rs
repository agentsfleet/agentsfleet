//! What the watch does when the kernel or `/proc` refuses it: the record is
//! lost and says why, never guessed at.

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd as _, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use af_core::test_util::trace::Capture;
use af_guest_wire::tree::{Tracked, Tracker as _, Whole};

use super::Watched;
use crate::error::Error;
use crate::track::EVENT_TRACK_FAILED;
use crate::track::handle::Handle;
use crate::track::held::held;

/// The operating system's reason under `failure`.
fn reason(failure: &Error) -> Option<io::ErrorKind> {
    std::error::Error::source(failure)
        .and_then(|cause| cause.downcast_ref::<io::Error>())
        .map(io::Error::kind)
}

/// A queue the kernel will not let the watch read loses the record: every
/// save reads every entry, and the refusal is logged with its code.
#[test]
fn a_queue_that_cannot_be_read_loses_the_record_and_says_why() {
    let capture = Capture::install();
    let Some(mut watched) = Watched::start(None) else {
        return;
    };
    // A directory is no queue, and reading it is refused.
    watched.watch.group = OwnedFd::from(File::open("/").unwrap());

    let drained = watched.watch.touched();

    assert!(matches!(drained, Tracked::Lost(Whole::TrackerFailed)));
    let logged = capture.only(EVENT_TRACK_FAILED);
    assert_eq!(logged.field("error_code"), Some("UZ-INTERNAL-003"));
}

/// A link that leads nowhere names no handle; a file system that cannot name
/// its files by handle is refused with its reason; and a handle is opened by
/// user 0 alone, or found gone once its file is: stale, or nameless.
#[test]
fn a_handle_is_none_for_a_link_that_leads_nowhere_and_refused_where_a_file_system_cannot_name_files()
 {
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("file");
    fs::write(&file, b"one").unwrap();
    let handle = Handle::of(&file).unwrap().unwrap();
    let disk = File::open(scratch.path()).unwrap();

    assert!(Handle::of(Path::new("/no/such/link")).unwrap().is_none());
    let unnamed = Handle::of(Path::new("/proc/self/status")).unwrap_err();
    let nul = Handle::of(Path::new("a\0b")).unwrap_err();
    assert_eq!(reason(&unnamed), Some(io::ErrorKind::Unsupported));
    assert_eq!(reason(&nul), Some(io::ErrorKind::InvalidInput));
    let opened = handle.open(disk.as_fd());
    if rustix::process::geteuid().is_root() {
        assert!(opened.unwrap().is_some(), "a file that is there is opened");
        fs::remove_file(&file).unwrap();
        // The kernel answers ESTALE only once the inode has left its cache;
        // until then it opens an inode with no name left, which `resolve`
        // reads as gone too.
        let gone = handle.open(disk.as_fd()).unwrap();
        assert!(
            gone.is_none_or(|opened| File::from(opened).metadata().unwrap().nlink() == 0),
            "one that is gone is stale, or an inode with no name left"
        );
    } else {
        assert_eq!(
            reason(&opened.unwrap_err()),
            Some(io::ErrorKind::PermissionDenied)
        );
    }
}

/// A refused maps read must not look like an empty set. PID 1 can belong
/// to the caller inside a container, so control access on the fixture itself.
#[test]
fn a_process_whose_files_the_caller_may_not_read_is_refused_not_taken_for_holding_none() {
    let scratch = tempfile::tempdir().unwrap();
    let (thread, process) = process_of(scratch.path(), "restricted", "");
    let device = MetadataExt::dev(&fs::metadata(&thread).unwrap());
    fs::set_permissions(thread.join("maps"), fs::Permissions::from_mode(0o000)).unwrap();
    let listed = held_of(scratch.path(), &process, device);

    if rustix::process::geteuid().is_root() {
        listed.unwrap();
    } else {
        assert_eq!(
            reason(&listed.unwrap_err()),
            Some(io::ErrorKind::PermissionDenied)
        );
    }
}

/// A process directory written as the kernel writes one, in `scratch`,
/// which a leaf lists by a name that reaches it from `/proc`: nothing of the
/// real `/proc` is read. Its first thread's memory is gone, as one whose first
/// thread ended reads, and one thread remains, holding what `maps` says.
fn process_of(scratch: &Path, name: &str, maps: &str) -> (PathBuf, String) {
    let process = scratch.join(name);
    fs::create_dir_all(process.join("task/7")).unwrap();
    fs::write(process.join("maps"), b"").unwrap();
    fs::write(process.join("task/7/maps"), maps).unwrap();
    let listed = format!("..{}", process.display());
    (process.join("task/7"), listed)
}

/// What `held` makes of the one process `listed`, on `device`.
fn held_of(scratch: &Path, listed: &str, device: u64) -> crate::error::Result<Vec<PathBuf>> {
    let leaf = scratch.join("cgroup.procs");
    fs::write(&leaf, format!("{listed}\n"))?;
    held(&leaf, device)
}

/// A leaf process whose first thread has ended holds nothing at its own
/// entry, so what it holds is read through a thread that remains: a shared
/// mapping and an open file are reported, once however many descriptors name
/// the file, and a descriptor closed since it was listed is nobody's. A process
/// none of whose threads has memory holds nothing.
#[test]
fn a_leaf_process_whose_first_thread_ended_is_read_through_a_thread_that_remains() {
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("held");
    fs::write(&file, b"held").unwrap();
    let device = MetadataExt::dev(&fs::metadata(&file).unwrap());
    let (major, minor) = (rustix::fs::major(device), rustix::fs::minor(device));
    let maps = format!(
        "7f0000000000-7f0000001000 rw-s 00000000 {major:02x}:{minor:02x} 4000000000 /held\n"
    );
    let (thread, listed) = process_of(scratch.path(), "process", &maps);
    fs::create_dir(thread.join("fd")).unwrap();
    symlink(&file, thread.join("fd/3")).unwrap();
    symlink("/no/such/file", thread.join("fd/4")).unwrap();
    symlink(&file, thread.join("fd/5")).unwrap();
    let (_thread, ghost) = process_of(scratch.path(), "ghost", "");

    let links = held_of(scratch.path(), &listed, device).unwrap();
    let nothing = held_of(scratch.path(), &ghost, device).unwrap();

    let named: Vec<_> = links
        .iter()
        .map(|link| {
            link.to_str()
                .unwrap()
                .rsplit("task/7/")
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    // Which descriptor names the file is the directory's order, not ours.
    let descriptors = named.iter().filter(|link| link.starts_with("fd/")).count();
    assert_eq!(
        (
            named.contains(&"map_files/7f0000000000-7f0000001000".to_owned()),
            descriptors
        ),
        (true, 1),
        "a file held through two descriptors is listed once: {named:?}"
    );
    assert_eq!(nothing, Vec::<PathBuf>::new(), "no thread has any memory");
}

/// A failure to read a process that is not the process being gone stands: a
/// descriptor directory that is no directory, and a memory map the kernel's
/// own format does not describe, are each refused, never taken for a process
/// that holds nothing.
#[test]
fn a_process_that_cannot_be_read_is_refused_not_taken_for_holding_none() {
    let scratch = tempfile::tempdir().unwrap();
    let device = MetadataExt::dev(&fs::metadata(scratch.path()).unwrap());
    let (thread, no_directory) = process_of(scratch.path(), "no-fd-directory", "");
    fs::write(
        thread.join("maps"),
        "00000000-00000001 r--p 00000000 00:00 0 /x\n",
    )
    .unwrap();
    fs::write(thread.join("fd"), b"a file, not a directory").unwrap();
    let (_thread, unreadable_map) =
        process_of(scratch.path(), "garbled-maps", "not a memory map\n");

    let fd = held_of(scratch.path(), &no_directory, device).unwrap_err();
    let map = held_of(scratch.path(), &unreadable_map, device).unwrap_err();

    assert_eq!(reason(&fd), Some(io::ErrorKind::NotADirectory));
    assert_eq!(reason(&map), Some(io::ErrorKind::Other));
}
