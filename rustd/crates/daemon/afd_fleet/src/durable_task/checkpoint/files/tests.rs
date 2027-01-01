//! Pure unit tests for checkpoint manifest resolution, packed/chunked range
//! planning, pagination, and object verification.
#![expect(
    clippy::expect_used,
    reason = "unit tests assert manifest parsing and range bounds loudly"
)]

use std::collections::BTreeMap;

use af_chunk_store::Resolved;
use af_core::{
    error_code,
    id::{ENTROPY_LEN, Uuid7},
};
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointCipher, CheckpointContent, CheckpointEntry, CheckpointFile,
    CheckpointObject, CheckpointObjectStatus, CheckpointPage, CheckpointPlaintext, CheckpointTier,
    DurableTaskFileEntry,
};
use jiff::Timestamp;

use super::super::{object_row::Object, page::Page};
use super::manifest::{apply_pages, entries_from_tree};
use super::open::verify_objects;
use super::stream::{SealedObject, plan_chunk_slices, slice_packed};
use super::{not_found_as_none, paginate};
use crate::durable_task::DurableTaskRefusal;

const INCOMPATIBLE: error_code::ErrorCode = error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE;

fn id(seed: u8) -> Uuid7 {
    Uuid7::encode(Timestamp::constant(1_767_225_600, 0), [seed; ENTROPY_LEN]).expect("uuid7")
}

fn chunk_object(object_id: &str, plaintext_size: u64) -> SealedObject {
    SealedObject(CheckpointObject {
        object_id: object_id.to_owned(),
        repository: "api:fleet".to_owned(),
        plaintext: CheckpointPlaintext {
            sha256: "a".repeat(64),
            size: plaintext_size,
            kind: "file".to_owned(),
        },
        status: CheckpointObjectStatus::Reused,
        cipher: CheckpointCipher::Plain,
        nonce: None,
        data_key: None,
        ciphertext_sha256: None,
        ciphertext_length: None,
        transfer: None,
    })
}

fn mock_row(obj: Uuid7, kind: &str, plaintext_size: i64, verified: bool) -> Object {
    Object {
        id: obj,
        content_identity: "c".repeat(64),
        plaintext_digest: "d".repeat(64),
        plaintext_size,
        kind: kind.to_owned(),
        format_version: i32::try_from(CHECKPOINT_FORMAT).expect("checkpoint format"),
        owner_checkpoint_id: id(33),
        owner_run_id: id(34),
        owner_fence: 1,
        bucket_reference: "b".to_owned(),
        cipher: <&str>::from(CheckpointCipher::Aes256Gcm).to_owned(),
        ciphertext_digest: None,
        ciphertext_length: None,
        accounted_bytes: plaintext_size,
        verified,
        tombstoned: false,
        nonce: vec![0; 12],
    }
}

fn sample_page(
    page_id: &Uuid7,
    obj_id: &Uuid7,
    history_id: &Uuid7,
) -> (BTreeMap<String, Page>, String) {
    let contents = CheckpointPage {
        page_number: 0,
        entries: vec![
            CheckpointEntry::File(CheckpointFile {
                path: "checkpoint.txt".to_owned(),
                executable: false,
                size: 5,
                tier: CheckpointTier::Required,
                content: CheckpointContent::Chunked {
                    objects: vec![obj_id.as_str().to_owned()],
                },
            }),
            CheckpointEntry::Directory {
                path: "out".to_owned(),
            },
            CheckpointEntry::Symlink {
                path: "out/latest".to_owned(),
                target: "../checkpoint.txt".to_owned(),
            },
        ],
        history_objects: vec![history_id.as_str().to_owned()],
        cache_trimmed: false,
    };
    let body = serde_json::to_vec(&contents).expect("encode page");
    let digest = af_core::etag::sha256_hex(&body);
    let root = af_crypto::checkpoint_digest::manifest_root([(page_id.as_str(), digest.as_str())]);
    let mut pages = BTreeMap::new();
    pages.insert(
        page_id.as_str().to_owned(),
        Page {
            id: page_id.clone(),
            number: 0,
            digest: Some(digest),
            body: Some(body),
        },
    );
    (pages, root)
}

#[test]
fn slice_packed_extracts_exact_subrange_and_rejects_out_of_bounds() {
    let bundle = b"0123456789abcdefghij";
    assert_eq!(
        slice_packed(bundle, 4, 6, 0, 6).expect("full").as_ref(),
        b"456789"
    );
    assert_eq!(
        slice_packed(bundle, 4, 6, 2, 5).expect("sub").as_ref(),
        b"678"
    );
    assert_eq!(
        slice_packed(bundle, 18, 5, 0, 5)
            .expect_err("bundle")
            .code(),
        INCOMPATIBLE
    );
    assert_eq!(
        slice_packed(bundle, 4, 6, 2, 7).expect_err("range").code(),
        INCOMPATIBLE
    );
}

#[test]
fn plan_chunk_slices_selects_only_overlapping_chunks_with_exact_offsets() {
    let (id1, id2, id3) = (
        id(1).as_str().to_owned(),
        id(2).as_str().to_owned(),
        id(3).as_str().to_owned(),
    );
    let mut objects = BTreeMap::new();
    objects.insert(id1.clone(), chunk_object(&id1, 10));
    objects.insert(id2.clone(), chunk_object(&id2, 10));
    objects.insert(id3.clone(), chunk_object(&id3, 5));
    let order = vec![id1.clone(), id2.clone(), id3.clone()];

    let slices = plan_chunk_slices(&order, &objects, 8, 22).expect("chunk plan");
    let [s0, s1, s2]: &[_; 3] = slices.as_slice().try_into().expect("3 slices");
    assert_eq!(
        (s0.object.0.object_id.as_str(), s0.start, s0.end),
        (id1.as_str(), 8, 10)
    );
    assert_eq!(
        (s1.object.0.object_id.as_str(), s1.start, s1.end),
        (id2.as_str(), 0, 10)
    );
    assert_eq!(
        (s2.object.0.object_id.as_str(), s2.start, s2.end),
        (id3.as_str(), 0, 2)
    );

    let mid = plan_chunk_slices(&order, &objects, 12, 15).expect("middle chunk");
    let [m0]: &[_; 1] = mid.as_slice().try_into().expect("1 slice");
    assert_eq!(
        (m0.object.0.object_id.as_str(), m0.start, m0.end),
        (id2.as_str(), 2, 5)
    );
    assert_eq!(
        plan_chunk_slices(&order, &objects, 30, 35)
            .err()
            .expect("oob")
            .code(),
        INCOMPATIBLE
    );
    assert_eq!(
        plan_chunk_slices(&[id(9).as_str().to_owned()], &objects, 0, 1)
            .err()
            .expect("missing")
            .code(),
        INCOMPATIBLE
    );
}

#[test]
fn apply_pages_projects_tagged_entries_without_history_and_paginates() {
    let (page_id, history_id, obj_id) = (id(11), id(12), id(13));
    let (pages, root) = sample_page(&page_id, &obj_id, &history_id);
    assert_eq!(
        apply_pages(
            &pages,
            &[page_id.as_str()],
            &root,
            true,
            &mut Resolved::default()
        )
        .expect_err("base history")
        .code(),
        INCOMPATIBLE
    );

    let mut tree = Resolved::default();
    apply_pages(&pages, &[page_id.as_str()], &root, false, &mut tree).expect("valid page");
    let entries = entries_from_tree(tree);
    let (first, total, cursor) = paginate(entries.clone(), None, 2);
    assert_eq!((total, first.len(), cursor.as_deref()), (3, 2, Some("out")));
    let (second, total2, cursor2) = paginate(entries, cursor.as_deref(), 2);
    assert_eq!((total2, second.len(), cursor2), (3, 1, None));
    assert_eq!(
        second.first(),
        Some(&DurableTaskFileEntry::Symlink {
            path: "out/latest".to_owned(),
            target: "../checkpoint.txt".to_owned(),
        })
    );

    let remove_tree = Resolved::from(BTreeMap::from([(
        "gone.txt".to_owned(),
        CheckpointEntry::Remove {
            path: "gone.txt".to_owned(),
        },
    )]));
    assert_eq!(entries_from_tree(remove_tree).len(), 0);
    assert_eq!(not_found_as_none(Ok(7_u32)).expect("ok"), Some(7));
    assert_eq!(
        not_found_as_none::<u32>(Err(DurableTaskRefusal::NotFound.into())).expect("not found"),
        None
    );
    assert_eq!(
        not_found_as_none::<u32>(Err(DurableTaskRefusal::CheckpointIncompatible.into()))
            .expect_err("incompatible")
            .code(),
        INCOMPATIBLE
    );
}

fn assert_bad_page(pages: &BTreeMap<String, Page>, id: &str, root: &str, label: &str) {
    assert_eq!(
        apply_pages(pages, &[id], root, false, &mut Resolved::default())
            .expect_err(label)
            .code(),
        INCOMPATIBLE
    );
}

#[test]
fn apply_pages_rejects_corrupt_missing_or_mismatched_pages() {
    let (page_id, history_id, obj_id) = (id(21), id(22), id(23));
    let (mut pages, root) = sample_page(&page_id, &obj_id, &history_id);
    let pid = page_id.as_str();

    assert_bad_page(&pages, pid, &"0".repeat(64), "root");
    assert_bad_page(&pages, id(99).as_str(), &root, "missing");

    let mut no_body = pages.clone();
    no_body.get_mut(pid).expect("page").body = None;
    assert_bad_page(&no_body, pid, &root, "body");

    let mut bad_num = pages.clone();
    bad_num.get_mut(pid).expect("page").number = 1;
    assert_bad_page(&bad_num, pid, &root, "ordinal");

    pages.get_mut(pid).expect("page").digest = Some("f".repeat(64));
    assert_bad_page(&pages, pid, &root, "digest");
}

#[test]
fn apply_pages_rejects_unsorted_and_verify_objects_rejects_invalid_rows() {
    let page_id = id(31);
    let unsorted = CheckpointPage {
        page_number: 0,
        entries: vec![
            CheckpointEntry::Directory { path: "z".into() },
            CheckpointEntry::Directory { path: "a".into() },
        ],
        history_objects: vec![],
        cache_trimmed: false,
    };
    let body = serde_json::to_vec(&unsorted).expect("unsorted");
    let digest = af_core::etag::sha256_hex(&body);
    let root = af_crypto::checkpoint_digest::manifest_root([(page_id.as_str(), digest.as_str())]);
    let mut pages = BTreeMap::new();
    pages.insert(
        page_id.as_str().to_owned(),
        Page {
            id: page_id.clone(),
            number: 0,
            digest: Some(digest),
            body: Some(body),
        },
    );
    assert_bad_page(&pages, page_id.as_str(), &root, "unsorted");

    let obj = id(32);
    let file = CheckpointFile {
        path: "a.txt".to_owned(),
        executable: false,
        size: 10,
        tier: CheckpointTier::Required,
        content: CheckpointContent::Chunked {
            objects: vec![obj.as_str().to_owned()],
        },
    };
    for (label, row) in [
        ("history", mock_row(obj.clone(), "history", 10, true)),
        ("unverified", mock_row(obj.clone(), "file", 10, false)),
        ("short", mock_row(obj.clone(), "file", 4, true)),
    ] {
        assert_eq!(
            verify_objects(&file, std::slice::from_ref(&obj), &[row])
                .expect_err(label)
                .code(),
            INCOMPATIBLE
        );
    }
    let empty_non_zero = CheckpointFile {
        path: "bad.txt".to_owned(),
        executable: false,
        size: 5,
        tier: CheckpointTier::Required,
        content: CheckpointContent::Chunked { objects: vec![] },
    };
    assert_eq!(
        verify_objects(&empty_non_zero, &[], &[])
            .expect_err("empty objects non-zero size")
            .code(),
        INCOMPATIBLE
    );
}
