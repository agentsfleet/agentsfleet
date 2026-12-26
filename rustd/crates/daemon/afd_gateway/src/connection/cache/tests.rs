//! Refresh races must never resurrect completed work or undo confirmed cancellation and expiry.

use super::{
    RunCache,
    snapshot::{RunRecord, RunSnapshot},
};
use crate::Result;
use af_core::id::Uuid7;
use afd_fleet::run::AssignedRun;
use jiff::Timestamp;

fn assigned_run() -> Result<AssignedRun> {
    Ok(AssignedRun {
        run_id: Uuid7::parse("019a3c00-0000-7000-8000-000000000001")?,
        expires_at: Timestamp::UNIX_EPOCH,
        target: None,
        reported: None,
    })
}

#[test]
fn an_old_refresh_cannot_resurrect_a_reported_run() -> Result<()> {
    let cache = RunCache::default();
    let assigned = assigned_run()?;
    let id = assigned.run_id.clone();
    cache.insert(assigned.clone());
    let revision = cache.0.read().revision;
    let snapshot = RunSnapshot::from_records([RunRecord::from(assigned)]);
    cache.forget(&id);
    cache.apply(snapshot, revision, &[]);
    assert!(!cache.0.read().records.contains_key(&id));
    Ok(())
}

#[test]
fn an_old_refresh_cannot_shorten_a_confirmed_renewal() -> Result<()> {
    let cache = RunCache::default();
    let assigned = assigned_run()?;
    let id = assigned.run_id.clone();
    cache.insert(assigned.clone());
    let revision = cache.0.read().revision;
    let snapshot = RunSnapshot::from_records([RunRecord::from(assigned)]);
    cache.extend_all(Timestamp::MAX);
    cache.apply(snapshot, revision, &[]);
    assert_eq!(
        cache
            .0
            .read()
            .records
            .get(&id)
            .map(|record| record.expires_at),
        Some(Timestamp::MAX)
    );
    Ok(())
}

#[test]
fn a_durable_cancel_still_applies_when_another_update_wins_the_refresh() -> Result<()> {
    let cache = RunCache::default();
    let assigned = assigned_run()?;
    let id = assigned.run_id.clone();
    cache.insert(assigned.clone());
    let revision = cache.0.read().revision;
    let mut record = RunRecord::from(assigned);
    record.cancelled = true;
    let snapshot = RunSnapshot::from_records([record]);
    cache.extend_all(Timestamp::MAX);
    cache.apply(snapshot, revision, std::slice::from_ref(&id));
    assert_eq!(
        cache
            .0
            .read()
            .records
            .get(&id)
            .map(|record| record.cancelled),
        Some(true)
    );
    Ok(())
}

/// A recheck can read the issue transaction's commit before the assignment records
/// the run; the assignment's own insert must not end the connection as a protocol error.
#[test]
fn an_assignment_records_a_run_a_concurrent_refresh_already_loaded() -> Result<()> {
    let cache = RunCache::default();
    let assigned = assigned_run()?;
    let id = assigned.run_id.clone();
    let revision = cache.0.read().revision;
    let mut loaded = RunRecord::from(assigned.clone());
    loaded.cancelled = true;
    loaded.expires_at = Timestamp::MAX;
    cache.apply(RunSnapshot::from_records([loaded]), revision, &[]);
    cache.insert(assigned);
    let state = cache.0.read();
    assert_eq!(state.records.len(), 1);
    let kept = state
        .records
        .get(&id)
        .map(|record| (record.cancelled, record.expires_at));
    assert_eq!(
        kept,
        Some((true, Timestamp::MAX)),
        "a loaded durable cancel and the later deadline survive the assignment"
    );
    Ok(())
}

/// A run that expires at `expires_at`, the `index`th this host holds.
fn held(index: usize, expires_at: Timestamp) -> Result<AssignedRun> {
    Ok(AssignedRun {
        run_id: Uuid7::parse(&format!("019a3c00-0000-7000-8000-{index:012x}"))?,
        expires_at,
        target: None,
        reported: None,
    })
}

/// The issuer in the database is the one bound: a host's runs are all held,
/// however many it was given.
#[test]
fn a_host_keeps_every_run_it_was_issued() -> Result<()> {
    let cache = RunCache::default();
    for index in 1..=65 {
        cache.insert(held(index, Timestamp::MAX)?);
    }
    assert_eq!(cache.0.read().records.len(), 65);
    Ok(())
}

/// A refresh that lost the race still carries a durable cancel, but a run the
/// connection already forgot stays forgotten: the cancel names nothing to mark.
#[test]
fn a_late_cancel_for_a_forgotten_run_leaves_it_forgotten() -> Result<()> {
    let cache = RunCache::default();
    let forgotten = assigned_run()?;
    let kept = held(2, Timestamp::MAX)?;
    let id = forgotten.run_id.clone();
    cache.insert(forgotten.clone());
    cache.insert(kept.clone());
    let revision = cache.0.read().revision;
    let mut cancelled = RunRecord::from(forgotten);
    cancelled.cancelled = true;
    let snapshot = RunSnapshot::from_records([cancelled, RunRecord::from(kept.clone())]);
    cache.forget(&id);
    cache.apply(snapshot, revision, std::slice::from_ref(&id));
    let state = cache.0.read();
    assert!(!state.records.contains_key(&id));
    assert_eq!(
        state
            .records
            .get(&kept.run_id)
            .map(|record| record.cancelled),
        Some(false)
    );
    Ok(())
}

/// A refresh no local update raced replaces the snapshot whole: a run it no
/// longer lists lapses, a run it lists again takes the durable deadline.
#[test]
fn an_unraced_refresh_replaces_the_whole_snapshot() -> Result<()> {
    let cache = RunCache::default();
    let kept = held(1, Timestamp::UNIX_EPOCH)?;
    let dropped = held(2, Timestamp::UNIX_EPOCH)?;
    cache.insert(kept.clone());
    cache.insert(dropped.clone());
    let revision = cache.0.read().revision;
    let mut renewed = RunRecord::from(kept.clone());
    renewed.expires_at = Timestamp::MAX;
    let added = held(3, Timestamp::MAX)?;
    let snapshot = RunSnapshot::from_records([renewed, RunRecord::from(added.clone())]);
    cache.apply(snapshot, revision, &[]);
    let state = cache.0.read();
    assert_eq!(state.records.len(), 2);
    assert!(!state.records.contains_key(&dropped.run_id));
    assert_eq!(
        state
            .records
            .get(&kept.run_id)
            .map(|record| record.expires_at),
        Some(Timestamp::MAX)
    );
    assert!(state.records.contains_key(&added.run_id));
    Ok(())
}
