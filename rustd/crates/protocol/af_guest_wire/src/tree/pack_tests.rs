//! A stream carries the files, directories and links of a tree, and nothing a
//! tree cannot be restored from.
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::{Duration, SystemTime};

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use tar::Archive;

use super::{SecondNames, pack};

/// What packing `.` of `dir` writes, as (path, modification time) per entry.
fn packed(dir: &Dir) -> Vec<(String, u64)> {
    let mut stream = Vec::new();
    pack(dir, &[Path::new(".")], SecondNames::Linked, &mut stream).unwrap();
    Archive::new(stream.as_slice())
        .entries()
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            (path, entry.header().mtime().unwrap())
        })
        .collect()
}

/// A socket a tenant left in its tree is no file to restore, so the stream
/// carries the files beside it alone.
#[test]
fn a_socket_in_the_tree_is_left_out_of_its_stream() {
    let scratch = tempfile::tempdir().unwrap();
    fs::write(scratch.path().join("a.txt"), "kept").unwrap();
    let _listening = UnixListener::bind(scratch.path().join("run.sock")).unwrap();
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();

    let entries = packed(&dir);

    let paths: Vec<_> = entries.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["a.txt"]);
}

/// A time before the epoch has no place in a stream's unsigned field: a
/// directory so dated packs as one with no time, and a later one keeps its own.
#[test]
fn a_directory_dated_before_the_epoch_packs_with_no_time_and_a_later_one_keeps_its_own() {
    let scratch = tempfile::tempdir().unwrap();
    for (name, time) in [
        ("old", SystemTime::UNIX_EPOCH - Duration::from_secs(1)),
        ("new", SystemTime::UNIX_EPOCH + Duration::from_secs(1_000)),
    ] {
        let path = scratch.path().join(name);
        fs::create_dir(&path).unwrap();
        fs::File::open(&path).unwrap().set_modified(time).unwrap();
    }
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();

    let entries = packed(&dir);

    assert_eq!(entries, [("new".to_owned(), 1_000), ("old".to_owned(), 0)]);
}
