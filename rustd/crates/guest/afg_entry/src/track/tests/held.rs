//! The files a leaf's processes hold: a write through a shared mapping
//! sends no event, so the file is reported for as long as it is mapped.

use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::process::{Command, Stdio};

use af_guest_wire::tree::Touched;

use super::Watched;

/// One page, mapped shared and writable over `file`.
struct Mapping(*mut libc::c_void);

/// The bytes mapped: a page on every machine these tests run on.
const MAPPED_BYTES: usize = 4096;

impl Mapping {
    fn of(file: &File) -> Self {
        // SAFETY: a fresh shared mapping of an open file, at an address the
        // kernel picks; nothing else refers to it.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                MAPPED_BYTES,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED, "{}", std::io::Error::last_os_error());
        Self(at)
    }

    /// Writes `byte` through the mapping.
    fn write(&self, byte: u8) {
        // SAFETY: the mapping is `MAPPED_BYTES` writable bytes, alive until
        // dropped.
        unsafe { self.0.cast::<u8>().write_volatile(byte) };
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the mapping this value made, unmapped once.
        unsafe { libc::munmap(self.0, MAPPED_BYTES) };
    }
}

/// The reports that say a tenant still holds something.
fn held(touched: &[Touched]) -> Vec<&Touched> {
    touched.iter().filter(|one| one.held).collect()
}

/// A file a listed process maps shared is reported at every drain while the
/// mapping stands, though writing through it sends no event; the close
/// that ends the mapping is an event; and after it nothing is reported.
#[test]
fn a_file_a_leaf_process_maps_shared_is_reported_while_it_is_mapped() {
    let listed = tempfile::NamedTempFile::new().unwrap();
    fs::write(listed.path(), format!("{}\n", std::process::id())).unwrap();
    let Some(watched) = Watched::start(Some(listed.path())) else {
        return;
    };
    let path = watched.workspace.join("mapped");
    fs::write(&path, [b'a'; MAPPED_BYTES]).unwrap();
    let mapping = {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        Mapping::of(&file)
    };
    let _setup = watched.drained();

    mapping.write(b'b');
    let while_mapped = watched.drained();
    drop(mapping);
    let unmapped = watched.drained();
    let after = watched.drained();

    let mapped = Touched {
        path: Some("mapped".into()),
        inode: None,
        bound: false,
        held: true,
    };
    assert_eq!(while_mapped, [mapped], "held, and no event for the write");
    assert_eq!(
        Watched::reported(&unmapped, "mapped"),
        Some((false, false)),
        "the mapping's end closes a file opened for writing"
    );
    assert_eq!(held(&unmapped), Vec::<&Touched>::new());
    assert_eq!(after, []);
}

/// A file another listed process holds open is reported held; a process
/// that is gone, and a file outside the workspace, are not.
#[test]
fn a_file_a_leaf_process_holds_open_is_reported_until_the_process_ends() {
    let listed = tempfile::NamedTempFile::new().unwrap();
    let Some(watched) = Watched::start(Some(listed.path())) else {
        return;
    };
    let outside = watched.scratch.path().join("outside");
    let inside = File::create(watched.workspace.join("log")).unwrap();
    let mut holder = Command::new("sleep")
        .arg("60")
        .stdout(Stdio::from(inside))
        .stderr(Stdio::from(File::create(&outside).unwrap()))
        .spawn()
        .unwrap();
    fs::write(listed.path(), format!("{}\n4194304\n", holder.id())).unwrap();
    let _setup = watched.drained();

    let while_held = watched.drained();
    holder.kill().unwrap();
    holder.wait().unwrap();
    let ended = watched.drained();

    let held_paths = |touched: &[Touched]| -> Vec<_> {
        held(touched)
            .into_iter()
            .filter_map(|one| one.path.clone())
            .collect()
    };
    assert_eq!(held_paths(&while_held), [Path::new("log")]);
    assert_eq!(held_paths(&ended), Vec::<&Path>::new());
}
