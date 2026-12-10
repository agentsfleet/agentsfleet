#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly on a fixture it cannot write"
)]

use std::fs::File;
use std::io::{self, Write as _};

use super::event_count;

/// A file holding `rendered`, open for reading as a cgroup's events file is.
fn rendering(rendered: &[u8]) -> File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(rendered).unwrap();
    file
}

#[test]
fn test_a_count_is_read_from_its_own_line() {
    let memory = b"low 0\nhigh 0\nmax 4\noom 2\noom_kill 3\noom_group_kill 7\n";

    assert_eq!(
        event_count(&rendering(memory), "oom_kill").unwrap(),
        Some(3)
    );
    assert_eq!(
        event_count(&rendering(b"oom_group_kill 7\n"), "oom_kill").unwrap(),
        None,
        "a group kill is another line"
    );
    assert_eq!(
        event_count(&rendering(b"max.imposed 3\nmax 0\n"), "max").unwrap(),
        Some(0),
        "an ancestor's refusals are another line"
    );
}

#[test]
fn test_a_line_that_is_no_count_reads_as_none() {
    for rendered in [b"oom_kill many\n".as_slice(), b"oom_kill\n", b""] {
        let read = event_count(&rendering(rendered), "oom_kill").unwrap();
        assert_eq!(read, None, "{rendered:?}");
    }
}

#[test]
fn test_invalid_utf8_and_oversized_events_files_return_invalid_data() {
    let bad_utf8 = event_count(&rendering(&[0xff, 0xfe]), "oom_kill").unwrap_err();
    assert_eq!(bad_utf8.kind(), io::ErrorKind::InvalidData);

    let oversized = vec![b'a'; 1024];
    let truncated = event_count(&rendering(&oversized), "oom_kill").unwrap_err();
    assert_eq!(truncated.kind(), io::ErrorKind::InvalidData);
}

/// A directory opens for reading and refuses every read, as a cgroup file
/// whose cgroup is gone does.
#[test]
fn test_a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let unreadable = File::open(dir.path()).unwrap();

    let refused = event_count(&unreadable, "frozen").unwrap_err();

    assert_eq!(refused.kind(), io::ErrorKind::IsADirectory);
}
