#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::ffi::OsString;

use super::{Integers, events};

/// `value` as the kernel would write it.
fn bytes<T: Integers>(value: &T) -> Vec<u8> {
    let start = std::ptr::from_ref(value).cast::<u8>();
    // SAFETY: `value` is a live structure of integers, read as its own
    // `size_of::<T>()` bytes.
    unsafe { std::slice::from_raw_parts(start, size_of::<T>()) }.to_vec()
}

/// One record of type `kind` whose handle holds `opaque`, then `name`.
fn record(kind: u8, opaque: &[u8], name: &[u8]) -> Vec<u8> {
    let handle = libc::file_handle {
        handle_bytes: u32::try_from(opaque.len()).unwrap(),
        handle_type: 1,
        f_handle: [],
    };
    let body: Vec<u8> = [bytes(&handle).as_slice(), opaque, name].concat();
    let header = libc::fanotify_event_info_fid {
        hdr: libc::fanotify_event_info_header {
            info_type: kind,
            pad: 0,
            len: u16::try_from(size_of::<libc::fanotify_event_info_fid>() + body.len()).unwrap(),
        },
        fsid: libc::__kernel_fsid_t { val: [7, 7] },
        handle: [],
    };
    [bytes(&header), body].concat()
}

/// One event of `mask` carrying `records`, as version `version`.
fn event(version: u8, mask: u64, records: &[u8]) -> Vec<u8> {
    let metadata_len = size_of::<libc::fanotify_event_metadata>();
    let metadata = libc::fanotify_event_metadata {
        event_len: u32::try_from(metadata_len + records.len()).unwrap(),
        vers: version,
        reserved: 0,
        metadata_len: u16::try_from(metadata_len).unwrap(),
        mask,
        fd: libc::FAN_NOFD,
        pid: 1,
    };
    [bytes(&metadata).as_slice(), records].concat()
}

const VERSION: u8 = libc::FANOTIFY_METADATA_VERSION;

#[test]
fn a_read_holds_each_event_with_the_directory_name_and_inode_it_names() {
    let named = record(
        libc::FAN_EVENT_INFO_TYPE_DFID_NAME,
        b"dir!",
        b"file\0\0\0\0",
    );
    let object = record(libc::FAN_EVENT_INFO_TYPE_FID, b"inode", b"");
    let itself = record(libc::FAN_EVENT_INFO_TYPE_DFID, b"dir!", b"");
    let buffer = [
        event(VERSION, libc::FAN_MODIFY, &[named, object].concat()),
        event(VERSION, libc::FAN_ATTRIB | libc::FAN_ONDIR, &itself),
        event(VERSION, libc::FAN_Q_OVERFLOW, &[]),
    ]
    .concat();

    let read = events(&buffer).unwrap();

    let by_name: Vec<_> = read
        .iter()
        .map(|event| event.named.as_ref().map(|(_, name)| name.clone()))
        .collect();
    assert_eq!(
        by_name,
        [
            Some(OsString::from("file")),
            Some(OsString::from(".")),
            None
        ]
    );
    let masks: Vec<_> = read.iter().map(|event| event.mask).collect();
    assert_eq!(
        masks,
        [
            libc::FAN_MODIFY,
            libc::FAN_ATTRIB | libc::FAN_ONDIR,
            libc::FAN_Q_OVERFLOW
        ]
    );
    let with_inode: Vec<_> = read.iter().map(|event| event.object.is_some()).collect();
    assert_eq!(with_inode, [true, false, false]);
    assert_ne!(
        read.first()
            .unwrap()
            .named
            .as_ref()
            .map(|(handle, _)| handle),
        read.first().unwrap().object.as_ref(),
        "the directory's handle and the inode's are each kept"
    );
}

#[test]
fn bytes_that_are_not_this_groups_events_are_refused() {
    let good = record(libc::FAN_EVENT_INFO_TYPE_FID, b"inode", b"");
    let mut cut = event(VERSION, libc::FAN_MODIFY, &good);
    cut.pop();
    let unterminated = record(libc::FAN_EVENT_INFO_TYPE_DFID_NAME, b"dir!", b"file");
    let too_long = record(libc::FAN_EVENT_INFO_TYPE_FID, &[0; 129], b"");
    // A record whose length says it ends before its own handle does.
    let short: Vec<u8> = [
        &[libc::FAN_EVENT_INFO_TYPE_FID, 0, 0, 0],
        good.split_at(4).1,
    ]
    .concat();
    let refused = [
        ("cut short", cut),
        (
            "another version",
            event(VERSION + 1, libc::FAN_MODIFY, &good),
        ),
        ("a record of a type never asked for", {
            event(VERSION, libc::FAN_MODIFY, &record(200, b"inode", b""))
        }),
        (
            "a name with no end",
            event(VERSION, libc::FAN_MODIFY, &unterminated),
        ),
        (
            "a handle longer than any",
            event(VERSION, libc::FAN_MODIFY, &too_long),
        ),
        (
            "a record shorter than its header",
            event(VERSION, libc::FAN_MODIFY, &short),
        ),
        ("less than one event's metadata", vec![0; 8]),
    ];

    for (what, buffer) in refused {
        assert!(events(&buffer).is_none(), "{what}");
    }
    assert_eq!(events(&[]).map(|read| read.len()), Some(0), "an empty read");
}
