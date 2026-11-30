#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::error::Error as _;
use std::io::{self, Seek as _, Write as _};

use tar::{Builder, EntryType, GnuExtSparseHeader, Header};

use super::check;

/// `bytes` in a fresh file, read from its start.
fn spool(bytes: &[u8]) -> std::fs::File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    file.rewind().unwrap();
    file
}

/// A header of `kind` claiming `size` bytes, with no bytes after it.
fn claiming(kind: EntryType, size: u64) -> [u8; 512] {
    let mut header = Header::new_gnu();
    header.set_path("././@LongLink").unwrap();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_cksum();
    *header.as_bytes()
}

/// Why `bytes` was refused, as the input and output failure says it.
fn refusal(bytes: &[u8]) -> Option<String> {
    let refused = check(&mut spool(bytes)).err()?;
    let cause = refused.source()?.downcast_ref::<io::Error>()?;
    assert_eq!(cause.kind(), io::ErrorKind::InvalidData);
    Some(cause.to_string())
}

const LONG: &str = "a long name record is longer than any path";

/// A long name or link record claiming more than a path and its NUL is
/// refused before tar would read it whole; one at the bound, and a long name
/// a builder packs, pass.
#[test]
fn a_forged_long_name_record_is_refused_before_tar_reads_it() {
    let mut packed = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_size(0);
    packed
        .append_data(&mut header, "d/".repeat(150), io::empty())
        .unwrap();
    let packed = packed.into_inner().unwrap();

    let name = refusal(&claiming(EntryType::GNULongName, 1 << 30));
    let link = refusal(&claiming(EntryType::GNULongLink, 4098));
    let at_bound = refusal(&claiming(EntryType::GNULongName, 4097));
    let built = refusal(&packed);

    assert_eq!(name.as_deref(), Some(LONG));
    assert_eq!(link.as_deref(), Some(LONG));
    assert_eq!(at_bound, None);
    assert_eq!(built, None);
    assert_eq!(
        packed.get(156),
        Some(&b'L'),
        "the builder packed a long name"
    );
}

/// A pax record, local or global, is refused: it could give the next entry
/// a size the walk does not step by.
#[test]
fn a_pax_record_is_refused() {
    let local = refusal(&claiming(EntryType::XHeader, 20));
    let global = refusal(&claiming(EntryType::XGlobalHeader, 20));

    let pax = Some("a pax record, which the guest agent never packs");
    assert_eq!(local.as_deref(), pax);
    assert_eq!(global.as_deref(), pax);
}

/// A sparse file's extension blocks are stepped over, so the forged record
/// after its data is still met.
#[test]
fn a_forged_record_after_a_sparse_files_extension_blocks_is_found() {
    let mut header = Header::new_gnu();
    header.set_path("holes").unwrap();
    header.set_entry_type(EntryType::GNUSparse);
    header.set_size(512);
    header.as_gnu_mut().unwrap().isextended[0] = 1;
    header.set_cksum();
    let mut extension = GnuExtSparseHeader::new();
    extension.sparse_mut()[0].set_offset(4096);
    extension.sparse_mut()[0].set_length(512);
    let mut bytes = header.as_bytes().to_vec();
    bytes.extend_from_slice(extension.as_mut_bytes());
    bytes.extend_from_slice(&[7; 512]);
    let clean = bytes.clone();
    bytes.extend_from_slice(&claiming(EntryType::GNULongName, 1 << 30));

    assert_eq!(refusal(&bytes).as_deref(), Some(LONG));
    assert_eq!(refusal(&clean), None);
}

/// A spool that will not read fails the check with the system's refusal,
/// which no end of stream is: an early end is left for tar to refuse.
#[test]
fn a_spool_that_will_not_read_fails_the_check_with_the_systems_refusal() {
    let directory = tempfile::tempdir().unwrap();
    let mut unreadable = std::fs::File::open(directory.path()).unwrap();

    let refused = check(&mut unreadable).unwrap_err();

    let cause = refused
        .source()
        .and_then(|cause| cause.downcast_ref::<io::Error>())
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::IsADirectory);
    assert!(check(&mut spool(b"")).is_ok(), "an empty stream ends early");
}
