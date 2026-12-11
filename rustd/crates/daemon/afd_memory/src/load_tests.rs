use jiff::Timestamp;

use super::*;

#[test]
fn hit_to_delta_and_append_helpers_respect_limits_and_visibility() {
    let mk_hit = |shared| MemoryHit {
        id: "k".into(),
        content: "fact".into(),
        score: 1.0,
        writer_fleet_id: None,
        shared,
    };
    assert_eq!(hit_to_delta(mk_hit(true)).visibility, Visibility::Workspace);
    assert_eq!(hit_to_delta(mk_hit(false)).visibility, Visibility::Fleet);

    let fleet_id =
        Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").unwrap_or_else(|_| unreachable!());
    let rec = |k: &str, c: &str| Record {
        fleet: fleet_id.clone(),
        key: k.into(),
        content: c.into(),
        category: "semantic".into(),
        visibility: Visibility::Fleet,
        created_at: Timestamp::UNIX_EPOCH,
        updated_at: Timestamp::UNIX_EPOCH,
    };
    let (mut seen, mut own, mut shared_out) = (HashSet::new(), Vec::new(), Vec::new());
    append_pg_own(
        vec![rec("a", "one"), rec("b", "two")],
        1,
        &mut seen,
        &mut own,
    );
    assert_eq!(own.len(), 1);
    let sh = |k: &str, c: &str| SharedMemory {
        writer_fleet_name: Cow::Borrowed("f"),
        writer_fleet_id: Cow::Borrowed("id"),
        updated_at: Timestamp::UNIX_EPOCH,
        key: Cow::Owned(k.into()),
        content: Cow::Owned(c.into()),
        category: Cow::Borrowed("semantic"),
    };
    append_pg_shared(
        vec![sh("a", "s1"), sh("b", "s2")],
        1,
        &mut seen,
        &mut shared_out,
    );
    assert_eq!(shared_out.len(), 1);
}
