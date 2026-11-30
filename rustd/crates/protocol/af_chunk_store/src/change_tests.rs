//! A change reads in a log as where it sits, never as tenant content.

use af_wire::durable_task::CheckpointEntry;
use zeroize::Zeroizing;

use super::{Change, ChunkKey};

#[test]
fn a_chunk_debugs_as_where_it_sits_and_how_big_it_is_never_its_bytes() {
    let chunk = Change::Chunk {
        key: ChunkKey::File {
            path: "notes/plan.md".to_owned(),
            index: 2,
        },
        bytes: Zeroizing::new(b"a tenant's private words".to_vec()),
    };

    assert_eq!(
        format!("{chunk:?}"),
        r#"Chunk { key: File { path: "notes/plan.md", index: 2 }, size: 24 }"#
    );
}

#[test]
fn an_entry_debugs_as_the_entry_it_lists() {
    let entry = Change::Entry(CheckpointEntry::Directory {
        path: "notes".to_owned(),
    });

    assert_eq!(
        format!("{entry:?}"),
        r#"Entry(Directory { path: "notes" })"#
    );
}
