//! Unit tests for `Memories::assemble_window`.

use af_core::id::{ENTROPY_LEN, Uuid7};
use af_wire::memory::{LOAD_SHARED_BYTES, Visibility};
use afd_api_wire::fleet::MemoryAccess;
use jiff::Timestamp;

use crate::{Memories, Record, WindowEntry};

#[expect(
    clippy::expect_used,
    reason = "fixed test timestamp encodes deterministically"
)]
fn id(seed: u8) -> Uuid7 {
    Uuid7::encode(Timestamp::constant(1_767_225_600, 0), [seed; ENTROPY_LEN]).expect("uuid7")
}

fn entry(
    fleet: Uuid7,
    writer_fleet_name: &str,
    key: &str,
    content: String,
    visibility: Visibility,
) -> WindowEntry {
    WindowEntry {
        writer_fleet_name: writer_fleet_name.to_owned(),
        record: Record {
            fleet,
            key: key.to_owned(),
            content,
            category: "core".to_owned(),
            visibility,
            created_at: Timestamp::constant(1_767_225_600, 0),
            updated_at: Timestamp::constant(1_767_225_601, 0),
        },
    }
}

#[test]
fn assemble_window_separates_own_and_shared_and_enforces_shared_budget() {
    let own_fleet = id(1);
    let peer_fleet = id(2);
    let grants = MemoryAccess {
        read: true,
        publish: true,
    };
    let entries = vec![
        entry(
            own_fleet.clone(),
            "",
            "own-key",
            "own value".to_owned(),
            Visibility::Fleet,
        ),
        entry(
            peer_fleet.clone(),
            "peer-fleet",
            "shared-fits",
            "fits".to_owned(),
            Visibility::Workspace,
        ),
        entry(
            peer_fleet.clone(),
            "peer-fleet",
            "shared-overflow",
            "x".repeat(LOAD_SHARED_BYTES + 1),
            Visibility::Workspace,
        ),
    ];

    let response = Memories::assemble_window(&own_fleet, grants, entries);
    assert!(response.publish);
    assert_eq!(response.memory.len(), 1);
    let own = response.memory.first();
    assert_eq!(own.map(|m| m.key.as_ref()), Some("own-key"));
    assert_eq!(response.shared.len(), 1);
    let shared = response.shared.first();
    assert_eq!(shared.map(|s| s.key.as_ref()), Some("shared-fits"));
    assert_eq!(
        shared.map(|s| s.writer_fleet_name.as_ref()),
        Some("peer-fleet")
    );
    assert_eq!(
        shared.map(|s| s.writer_fleet_id.as_ref()),
        Some(peer_fleet.as_str())
    );
}

#[test]
fn assemble_window_handles_empty_input() {
    let own_fleet = id(3);
    let response = Memories::assemble_window(
        &own_fleet,
        MemoryAccess {
            read: false,
            publish: false,
        },
        Vec::new(),
    );
    assert!(!response.publish);
    assert_eq!(response.memory.len(), 0);
    assert_eq!(response.shared.len(), 0);
}
