//! Where a manifest file's bytes are stored, and the one check the daemon and
//! a restore both make before reading them: the objects a file names hold
//! exactly its bytes, with every sum checked.

use af_wire::durable_task::{
    BuildCacheCaps, BuildCacheSettings, CheckpointContent, CheckpointFile, CheckpointTier,
};
use af_wire::subagent_verb::WorkspaceMode;
use garde::Validate;
use serde_json::json;

const BUNDLE: &str = "01900000-0000-7000-8000-000000000001";
const CHUNK: &str = "01900000-0000-7000-8000-000000000002";
/// The plaintext the bundle registered: a full one.
const BUNDLE_BYTES: u32 = 4 * 1024 * 1024;
const CHUNK_BYTES: u64 = 8 * 1024 * 1024;

fn file(size: u64, content: CheckpointContent) -> CheckpointFile {
    CheckpointFile {
        path: "src/lib.rs".to_owned(),
        executable: false,
        size,
        tier: CheckpointTier::Required,
        content,
    }
}

fn packed(offset: u32, length: u32) -> CheckpointContent {
    CheckpointContent::Packed {
        bundle_object_id: BUNDLE.to_owned(),
        offset,
        length,
    }
}

fn chunked(count: usize) -> CheckpointContent {
    CheckpointContent::Chunked {
        objects: vec![CHUNK.to_owned(); count],
    }
}

/// The plaintext size each registered object answers with.
fn registered(id: &str) -> Option<u64> {
    match id {
        BUNDLE => Some(u64::from(BUNDLE_BYTES)),
        CHUNK => Some(CHUNK_BYTES),
        _ => None,
    }
}

#[test]
fn a_file_fits_only_when_its_objects_hold_exactly_its_bytes() {
    let fitting = [
        file(0, chunked(0)),
        file(CHUNK_BYTES, chunked(1)),
        file(3 * CHUNK_BYTES, chunked(3)),
        file(12, packed(0, 12)),
        file(12, packed(BUNDLE_BYTES - 12, 12)),
    ];
    for fits in &fitting {
        assert!(fits.fits(registered), "{fits:?} holds its bytes");
    }
}

#[test]
fn a_file_whose_objects_miss_its_bytes_is_refused() {
    let past_end = BUNDLE_BYTES - 11;
    let refused = [
        ("a file with bytes naming no object", file(1, chunked(0))),
        (
            "chunks short of the size",
            file(CHUNK_BYTES + 1, chunked(1)),
        ),
        ("chunks past the size", file(CHUNK_BYTES, chunked(2))),
        (
            "a slice past the bundle's end",
            file(12, packed(past_end, 12)),
        ),
        (
            "an offset at the integer's end",
            file(12, packed(u32::MAX, 12)),
        ),
        ("a slice longer than the file", file(11, packed(0, 12))),
        ("a slice shorter than the file", file(13, packed(0, 12))),
        ("an empty slice", file(0, packed(0, 0))),
    ];
    for (why, file) in &refused {
        assert!(!file.fits(registered), "{why} is refused");
    }
    let unregistered = file(12, packed(0, 12));
    assert!(
        !unregistered.fits(|_id| None),
        "a bundle no registration names holds nothing"
    );
    let wraps = file(u64::MAX, chunked(3));
    assert!(
        !wraps.fits(|_id| Some(u64::MAX / 2 + 1)),
        "chunk sizes that wrap a u64 never add up to the file"
    );
}

#[test]
fn each_storage_kind_names_its_objects_in_read_order() {
    assert_eq!(file(0, chunked(0)).objects(), Vec::<String>::new());
    assert_eq!(file(24, chunked(2)).objects(), [CHUNK, CHUNK]);
    assert_eq!(file(12, packed(40, 12)).objects(), [BUNDLE]);
}

#[test]
fn the_storage_kind_is_tagged_and_closed_on_the_wire() -> serde_json::Result<()> {
    let value = serde_json::to_value(file(12, packed(40, 12)))?;
    assert_eq!(
        value,
        json!({"path": "src/lib.rs", "executable": false, "size": 12, "content":
            {"storage": "packed", "bundle_object_id": BUNDLE, "offset": 40, "length": 12}})
    );
    let empty = serde_json::to_value(file(0, chunked(0)))?;
    assert_eq!(
        empty.pointer("/content"),
        Some(&json!({"storage": "chunked", "objects": []}))
    );
    let extra = json!({"path": "a", "executable": false, "size": 0,
        "content": {"storage": "chunked", "objects": [], "offset": 0}});
    assert!(refused(&extra), "{extra}");
    let unnamed = json!({"path": "a", "executable": false, "size": 0,
        "content": {"storage": "empty"}});
    assert!(refused(&unnamed), "{unnamed}");
    let negative = json!({"path": "a", "executable": false, "size": 1,
        "content": {"storage": "packed", "bundle_object_id": BUNDLE, "offset": -1, "length": 1}});
    assert!(refused(&negative), "{negative}");
    Ok(())
}

/// Whether `value` fails to read as a checkpoint file.
fn refused(value: &serde_json::Value) -> bool {
    serde_json::from_value::<CheckpointFile>(value.clone()).is_err()
}

#[test]
fn a_bundle_identity_is_a_uuidv7() {
    let mut named = file(12, packed(0, 12));
    assert_eq!(
        named.validate().map_err(|report| report.to_string()),
        Ok(())
    );
    named.content = CheckpointContent::Packed {
        bundle_object_id: "not-an-object".to_owned(),
        offset: 0,
        length: 12,
    };
    assert!(named.validate().is_err());
}

#[test]
fn build_cache_tier_serializes_and_settings_validate_safely() -> serde_json::Result<()> {
    let mut cached = file(12, packed(0, 12));
    cached.tier = CheckpointTier::BuildCache;
    let value = serde_json::to_value(&cached)?;
    assert_eq!(value.get("tier"), Some(&json!("build_cache")));
    assert_eq!(serde_json::from_value::<CheckpointFile>(value)?, cached);

    let defaults = BuildCacheSettings::default();
    assert!(defaults.validate().err().is_none());
    assert_eq!(BuildCacheCaps::default(), defaults.caps());
    assert_eq!(WorkspaceMode::parse("branch"), Some(WorkspaceMode::Branch));
    assert_eq!(WorkspaceMode::parse("unknown"), None);
    let mut bad = defaults;
    bad.directories.push(".git".to_owned());
    assert!(bad.validate().err().is_some());
    Ok(())
}
