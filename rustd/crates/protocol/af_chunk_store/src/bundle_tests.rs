//! Small files pack into bundles that seal like any object and restore byte
//! for byte; an edit packs only the edited file again.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject,
    CheckpointObjectStatus, CheckpointPlaintext,
};
use base64::Engine as _;
use zeroize::Zeroizing;

use super::{BUNDLE_BYTES, Bundle, Member, PACKED_BELOW, Packer, packs};
use crate::{Resolved, open, seal};

type Checked<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const WORKSPACE: &str = "019f0000-0000-7000-8000-000000000001";
const KEY: [u8; af_crypto::KEY_LEN] = [7; af_crypto::KEY_LEN];
const ROTATED: [u8; af_crypto::KEY_LEN] = [8; af_crypto::KEY_LEN];
const KIB: usize = 1024;

/// `length` bytes no two files share, so each is found only where it was put.
fn content(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (0..length)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            state.to_be_bytes()[0]
        })
        .collect()
}

fn file(path: &str, size: usize, content: CheckpointContent) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size: size as u64,
        content,
        tier: af_wire::durable_task::CheckpointTier::Required,
    })
}

/// The `n`th object identity of a save.
fn object_id(n: usize) -> String {
    format!("019f0000-0000-7000-8000-{n:012x}")
}

/// An object registered for `plaintext` under `key`, ready to seal.
fn registered(id: &str, plaintext: &[u8], key: [u8; af_crypto::KEY_LEN]) -> CheckpointObject {
    // Each identity differs in its last digits, so each object's nonce does.
    let mut nonce = [0_u8; af_crypto::NONCE_LEN];
    for (slot, byte) in nonce.iter_mut().zip(id.bytes().rev()) {
        *slot = byte;
    }
    CheckpointObject {
        object_id: id.to_owned(),
        repository: "owner/repository".to_owned(),
        plaintext: CheckpointPlaintext {
            sha256: af_core::etag::sha256_hex(plaintext),
            size: plaintext.len() as u64,
            kind: "file".to_owned(),
        },
        status: CheckpointObjectStatus::Missing,
        cipher: CheckpointCipher::default(),
        nonce: Some(base64::prelude::BASE64_STANDARD.encode(nonce)),
        data_key: Some(base64::prelude::BASE64_STANDARD.encode(key)),
        ciphertext_sha256: None,
        ciphertext_length: None,
        transfer: None,
    }
}

/// What a save stored: each object's plaintext and its sealed bytes.
#[derive(Default)]
struct Saved {
    plaintext: BTreeMap<String, Vec<u8>>,
    sealed: BTreeMap<String, Vec<u8>>,
}

impl Saved {
    /// Seals `plaintext` as a new object, answering its identity.
    fn store(&mut self, plaintext: &[u8]) -> Checked<String> {
        let id = object_id(self.plaintext.len() + 1);
        let workspace = Uuid7::parse(WORKSPACE)?;
        let mut object = registered(&id, plaintext, KEY);
        let sealed = seal(&workspace, &mut object, Zeroizing::new(plaintext.to_vec()))?;
        self.plaintext.insert(id.clone(), plaintext.to_vec());
        self.sealed.insert(id.clone(), sealed);
        Ok(id)
    }

    /// The plaintext `id` opens to under `key`.
    fn open(&self, id: &str, key: [u8; af_crypto::KEY_LEN]) -> Checked<Vec<u8>> {
        let sealed = self.sealed.get(id).ok_or("no such object")?.clone();
        let plaintext = self.plaintext.get(id).ok_or("no such object")?;
        let mut object = registered(id, plaintext, key);
        object.ciphertext_sha256 = Some(af_core::etag::sha256_hex(&sealed));
        object.ciphertext_length = Some(sealed.len() as u64);
        let workspace = Uuid7::parse(WORKSPACE)?;
        Ok(open(&workspace, &mut object, sealed)?.expose().to_vec())
    }

    /// Stores `bundle` and lists each file it holds.
    fn bundle(
        &mut self,
        bundle: &Bundle,
        sizes: &BTreeMap<&str, usize>,
    ) -> Checked<Vec<CheckpointEntry>> {
        let id = self.store(&bundle.bytes)?;
        bundle
            .members
            .iter()
            .map(|member| {
                let size = *sizes.get(member.path.as_str()).ok_or("an unknown member")?;
                Ok(file(
                    &member.path,
                    size,
                    CheckpointContent::Packed {
                        bundle_object_id: id.clone(),
                        offset: member.offset,
                        length: member.length,
                    },
                ))
            })
            .collect()
    }
}

/// Saves `files` in path order as a save does: empty files name nothing,
/// small ones pack, larger ones keep a chunk of their own.
fn save(saved: &mut Saved, files: &BTreeMap<String, Vec<u8>>) -> Checked<Vec<CheckpointEntry>> {
    let sizes: BTreeMap<&str, usize> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.len()))
        .collect();
    let mut packer = Packer::default();
    let mut entries = Vec::new();
    for (path, bytes) in files {
        let size = bytes.len();
        if size == 0 {
            entries.push(file(
                path,
                0,
                CheckpointContent::Chunked { objects: vec![] },
            ));
        } else if packs(size as u64) {
            if let Some(bundle) = packer.add(path.clone(), bytes)? {
                entries.extend(saved.bundle(&bundle, &sizes)?);
            }
        } else {
            let id = saved.store(bytes)?;
            entries.push(file(
                path,
                size,
                CheckpointContent::Chunked { objects: vec![id] },
            ));
        }
    }
    if let Some(bundle) = packer.finish() {
        entries.extend(saved.bundle(&bundle, &sizes)?);
    }
    Ok(entries)
}

/// Each file of `tree`, read back from what `saved` opens; each object is
/// opened once, as a restore reads it.
fn restored(saved: &Saved, tree: &Resolved) -> Checked<BTreeMap<String, Vec<u8>>> {
    let mut opened = BTreeMap::new();
    for id in tree.read_order() {
        opened.insert(id.clone(), saved.open(id, KEY)?);
    }
    let object = |id: &String| opened.get(id).ok_or("an object the read order missed");
    let mut files = BTreeMap::new();
    for entry in tree.entries().values() {
        let CheckpointEntry::File(file) = entry else {
            continue;
        };
        let bytes = match &file.content {
            CheckpointContent::Chunked { objects } => {
                let mut bytes = Vec::new();
                for id in objects {
                    bytes.extend_from_slice(object(id)?);
                }
                bytes
            }
            CheckpointContent::Packed {
                bundle_object_id,
                offset,
                length,
            } => {
                let start = *offset as usize;
                object(bundle_object_id)?
                    .get(start..start + *length as usize)
                    .ok_or("a slice past its bundle")?
                    .to_vec()
            }
        };
        files.insert(file.path.clone(), bytes);
    }
    Ok(files)
}

/// The workspace the Dimension names: 10,000 small files of varied size near
/// 2 KiB, some empty files, and one 2 MiB file.
fn workspace() -> BTreeMap<String, Vec<u8>> {
    let mut files: BTreeMap<String, Vec<u8>> = (0..10_000_u64)
        .map(|n| (format!("f{n:05}"), content(n, 2 * KIB - (n % 97) as usize)))
        .collect();
    for n in 0..3 {
        files.insert(format!("empty-{n}"), Vec::new());
    }
    files.insert("large.bin".to_owned(), content(u64::MAX, 2 * KIB * KIB));
    files
}

#[test]
fn test_small_files_pack_into_4mib_bundles_and_restore_identically() -> Checked {
    let files = workspace();
    let mut saved = Saved::default();
    let mut tree = Resolved::default();
    for entry in save(&mut saved, &files)? {
        tree.apply(entry)?;
    }

    assert!(saved.sealed.len() <= 15, "{} objects", saved.sealed.len());
    let order: Vec<&String> = tree.read_order().collect();
    let distinct: std::collections::BTreeSet<&&String> = order.iter().collect();
    assert_eq!(order.len(), distinct.len(), "each bundle is read once");
    assert_eq!(restored(&saved, &tree)?, files);

    // The sealed bytes hold no file's plaintext, and another key opens none.
    for (id, sealed) in &saved.sealed {
        let plaintext = saved.plaintext.get(id).ok_or("no such object")?;
        let sample = plaintext.get(..16).ok_or("a short object")?;
        assert!(
            !sealed.windows(sample.len()).any(|window| window == sample),
            "{id}"
        );
        assert!(
            saved.open(id, ROTATED).is_err(),
            "{id} opened under a rotated key"
        );
    }

    // An edit to one file packs that file alone: one new bundle, and every
    // other file still reads from the bundle it was saved in.
    let before = saved.sealed.len();
    let edited = content(42_420, 2 * KIB);
    let delta = BTreeMap::from([("f04242".to_owned(), edited.clone())]);
    let delta = save(&mut saved, &delta)?;
    assert_eq!(
        saved.sealed.len(),
        before + 1,
        "repacked more than the edit"
    );
    let unchanged = tree.clone();
    for entry in delta {
        tree.apply(entry)?;
    }
    let moved: Vec<&String> = tree
        .entries()
        .iter()
        .filter(|(path, entry)| unchanged.entries().get(*path) != Some(entry))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(moved, ["f04242"]);
    let mut expected = files;
    expected.insert("f04242".to_owned(), edited);
    assert_eq!(restored(&saved, &tree)?, expected);
    Ok(())
}

#[test]
fn a_file_that_would_pass_the_bundle_starts_the_next_one() -> Checked {
    let quarter = (BUNDLE_BYTES / 4) as usize - 1;
    let mut packer = Packer::default();
    for path in ["a", "b", "c", "d"] {
        assert!(
            packer.add(path.to_owned(), &vec![1; quarter])?.is_none(),
            "{path}"
        );
    }
    let finished = packer
        .add("e".to_owned(), &[2; 5])?
        .ok_or("a full bundle is finished")?;
    assert_eq!(finished.bytes.len(), 4 * quarter);
    let offsets: Vec<u32> = finished
        .members
        .iter()
        .map(|member| member.offset)
        .collect();
    let quarter = u32::try_from(quarter)?;
    assert_eq!(offsets, [0, quarter, 2 * quarter, 3 * quarter]);
    let last = packer.finish().ok_or("the next bundle holds e")?;
    assert_eq!(
        last.members,
        [Member {
            path: "e".to_owned(),
            offset: 0,
            length: 5
        }]
    );
    assert!(packer.finish().is_none());
    Ok(())
}

#[test]
fn only_a_small_file_that_is_not_empty_is_packed() -> Checked {
    let mut packer = Packer::default();
    packer
        .add("empty".to_owned(), &[])
        .err()
        .ok_or("an empty file was packed")?;
    let large = vec![0; usize::try_from(PACKED_BELOW).unwrap_or(usize::MAX)];
    packer
        .add("large".to_owned(), &large)
        .err()
        .ok_or("a large file was packed")?;
    assert!(packer.finish().is_none(), "a refused file is not packed");
    assert!(packs(1) && packs(PACKED_BELOW - 1));
    assert!(!packs(0) && !packs(PACKED_BELOW));
    Ok(())
}

#[test]
fn the_same_files_in_the_same_order_pack_the_same_bundles() -> Checked {
    let files = workspace();
    let pack = || -> Checked<Vec<(Vec<u8>, Vec<Member>)>> {
        let mut packer = Packer::default();
        let mut bundles = Vec::new();
        for (path, bytes) in files.iter().filter(|(_, bytes)| packs(bytes.len() as u64)) {
            if let Some(bundle) = packer.add(path.clone(), bytes)? {
                bundles.push((bundle.bytes.to_vec(), bundle.members));
            }
        }
        if let Some(bundle) = packer.finish() {
            let dbg = format!("{bundle:?}");
            assert!(dbg.contains("Bundle") && dbg.contains("members"));
            bundles.push((bundle.bytes.to_vec(), bundle.members));
        }
        Ok(bundles)
    };
    assert!(pack()? == pack()?, "a second read packs other bundles");
    Ok(())
}
