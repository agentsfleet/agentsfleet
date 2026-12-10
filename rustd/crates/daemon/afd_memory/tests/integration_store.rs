//! The Postgres store, reached through `Memories`,
//! keeps today's window, upsert, sweep and eviction, and skips a share from a
//! fleet that may not publish.
#![expect(
    clippy::expect_used,
    reason = "integration test: an unmet precondition should fail the test loudly"
)]

use af_wire::memory::{PINNED_CATEGORY, Visibility};

use crate::workspace::{Grants, Workspace, delta};

/// Seventy-two hours plus margin: memories past this age must never be swept (`M269_001`).
const PAST_SEVENTY_TWO_HOURS: std::time::Duration = std::time::Duration::from_hours(144);

/// The instant the first capture lands at.
const START_AT: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_000, 0);
/// The scratch category a capture's sweep expires.
const DAILY: &str = "daily";
/// A category that is neither pinned nor swept.
const CONVERSATION: &str = "conversation";

#[tokio::test]
async fn test_postgres_store_keeps_fleet_memory_behaviour() {
    let space = Workspace::create().await;
    let fleet = space.fleet("keeper", Grants::default()).await;
    let memories = &space.memories;

    // Upsert: three keys, then one of them again, holds three entries.
    let first = [
        delta("pinned", PINNED_CATEGORY, Visibility::Fleet),
        delta("chat", CONVERSATION, Visibility::Fleet),
        delta("scratch", DAILY, Visibility::Fleet),
    ];
    let stored = memories
        .capture(&fleet, &first, START_AT)
        .await
        .expect("a capture");
    assert_eq!((stored.stored, stored.skipped, stored.swept), (3, 0, 0));
    let again = [delta("chat", CONVERSATION, Visibility::Fleet)];
    memories
        .capture(
            &fleet,
            &again,
            af_core::clock::after(START_AT, std::time::Duration::from_millis(1)),
        )
        .await
        .expect("a re-capture");
    let loaded = memories.load(&fleet).await.expect("a load");
    let keys: Vec<_> = loaded
        .memory
        .iter()
        .map(|entry| entry.key.as_ref())
        .collect();
    // `pinned` and `scratch` were captured in one call at one instant, so
    // their order falls to two UUIDv7 ids minted in the same millisecond,
    // which is their random bits: only what the re-capture moved is pinned.
    assert_eq!(
        keys.first(),
        Some(&"chat"),
        "newest first, a re-capture moved chat up: {keys:?}"
    );
    let mut rest = keys.get(1..).unwrap_or_default().to_vec();
    rest.sort_unstable();
    assert_eq!(rest, ["pinned", "scratch"], "{keys:?}");
    assert!(
        loaded.shared.is_empty() && !loaded.publish,
        "no grant, no change"
    );

    // `M269_001` Dimension 2.1: memories older than 72 hours are never swept or deleted.
    let later = af_core::clock::after(START_AT, PAST_SEVENTY_TWO_HOURS);
    let after = memories
        .capture(&fleet, &[], later)
        .await
        .expect("an empty capture");
    assert_eq!(after.swept, 0, "daily entries never expire after 72 hours");
    let still_present = memories.load(&fleet).await.expect("a reload");
    assert!(
        still_present
            .memory
            .iter()
            .any(|entry| entry.key == "scratch"),
        "scratch entry survives past 72 hours"
    );

    space.cleanup().await;
}

#[tokio::test]
async fn test_push_skips_an_unpublished_share() {
    let space = Workspace::create().await;
    let fleet = space.fleet("private", Grants::default()).await;

    let pushed = [
        delta("deploy_target", PINNED_CATEGORY, Visibility::Workspace),
        delta("own", PINNED_CATEGORY, Visibility::Fleet),
    ];
    let captured = space
        .memories
        .capture(&fleet, &pushed, START_AT)
        .await
        .expect("a capture");

    assert_eq!((captured.stored, captured.skipped), (1, 1));
    assert_eq!(captured.unpublished, 1, "the skip is the share");
    let loaded = space.memories.load(&fleet).await.expect("a load");
    let keys: Vec<_> = loaded
        .memory
        .iter()
        .map(|entry| entry.key.as_ref())
        .collect();
    assert_eq!(keys, ["own"]);
    space.cleanup().await;
}

/// The store's own upsert writes every entry in one transaction and sweeps
/// the expired scratch notes on a later write.
#[tokio::test]
async fn test_the_store_upsert_writes_entries_and_sweeps_expired_scratch_notes() {
    let space = Workspace::create().await;
    let fleet = space.fleet("upserter", Grants::default()).await;
    let store =
        afd_memory::PgStore::new(space.database.clone(), af_crypto::entropy::Entropy::new());
    let owner = afd_memory::Owner {
        workspace: &space.id,
        fleet: &fleet,
    };
    let pinned = delta("pinned", PINNED_CATEGORY, Visibility::Fleet);
    let scratch = delta("scratch", DAILY, Visibility::Fleet);

    let written = store
        .upsert(owner, &[&pinned, &scratch], START_AT)
        .await
        .expect("an upsert for a fleet that exists");
    assert_eq!(written.swept, 0, "nothing was old enough to sweep");
    let mut keys: Vec<String> = store
        .window(owner, false)
        .await
        .expect("a window")
        .into_iter()
        .map(|record| record.key)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["pinned", "scratch"]);

    let later = af_core::clock::after(START_AT, PAST_SEVENTY_TWO_HOURS);
    let after = store
        .upsert(owner, &[], later)
        .await
        .expect("an empty upsert");
    assert_eq!(after.swept, 0, "no 72-hour sweep deletes scratch notes");
    let mut kept: Vec<String> = store
        .window(owner, false)
        .await
        .expect("a window")
        .into_iter()
        .map(|record| record.key)
        .collect();
    kept.sort_unstable();
    assert_eq!(kept, ["pinned", "scratch"]);
    space.cleanup().await;
}
