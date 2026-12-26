//! Scoped reads, cross-fleet hiding, and unreadable enum row refusal.
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

use crate::support;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::paging::{Walk, Walked};
use afd_cron::Schedule;
use afd_db::test_util::mint_id;

use self::support::CronLane;

const NIGHTLY: &str = "0 3 * * *";

async fn page(lane: &CronLane, workspace: &Uuid7, walk: Walk) -> Walked<Schedule> {
    lane.store
        .list(workspace, &lane.fleet_id(), &walk)
        .await
        .expect("a page")
}

fn ids(page: &Walked<Schedule>) -> Vec<&Uuid7> {
    page.rows.iter().map(|row| &row.schedule_id).collect()
}

/// Every page of the fleet's schedules, `limit` rows at most in each.
async fn walked(lane: &CronLane, limit: u32) -> Vec<Vec<Uuid7>> {
    let mut pages = Vec::new();
    let mut walk = Walk::first(limit);
    loop {
        let read = page(lane, &lane.workspace_id(), walk).await;
        pages.push(ids(&read).into_iter().cloned().collect());
        let Some(after) = read.next else {
            return pages;
        };
        walk = Walk {
            after: Some(after),
            limit,
        };
    }
}

// Value: protects=a person and a fleet can reach every schedule, however many
// and however long; fails_when=a page repeats or skips a row that shares its
// instant with the next, or fifty long messages are read at once; seam=the live
// statement.
#[tokio::test]
async fn a_walk_reads_each_schedule_once_and_ends_a_page_early_for_long_messages() {
    let lane = CronLane::open().await;
    let mut made = Vec::new();
    for _ in 0..5 {
        made.push(lane.create(NIGHTLY).await.schedule_id);
    }
    let mut conn = lane.connection().await;
    // All five made at one instant: the identifier alone orders them.
    sqlx::query("UPDATE fleet.schedules SET created_at = now() WHERE fleet_id = $1")
        .bind(lane.fleet_id())
        .execute(&mut *conn)
        .await
        .expect("one instant");
    made.sort();

    let pages = walked(&lane, 2).await;
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 1]);
    assert_eq!(pages.concat(), made);

    // Two of 600,000 bytes pass a mebibyte, and one of two mebibytes is a page
    // of its own.
    for (schedule, bytes) in made.iter().zip([600_000, 600_000, 10, 2 << 20, 10]) {
        sqlx::query("UPDATE fleet.schedules SET message = repeat('m', $2) WHERE id = $1")
            .bind(schedule)
            .bind(bytes)
            .execute(&mut *conn)
            .await
            .expect("a long message");
    }
    let pages = walked(&lane, 50).await;
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2, 1, 1]);
    assert_eq!(pages.concat(), made);
}

#[tokio::test]
async fn reads_are_scoped_by_workspace_and_fleet() {
    let lane = CronLane::open().await;
    let created = lane.create(NIGHTLY).await;

    let listed = page(&lane, &lane.workspace_id(), Walk::first(50)).await;
    assert_eq!(ids(&listed), [&created.schedule_id]);
    assert_eq!(listed.next, None);

    let one = lane
        .store
        .one_in_workspace(&lane.workspace_id(), &lane.fleet_id(), &created.schedule_id)
        .await
        .expect("one");
    assert_eq!(
        one.map(|s| s.schedule_id),
        Some(created.schedule_id.clone())
    );

    let foreign_workspace = mint_id();
    let foreign = page(&lane, &foreign_workspace, Walk::first(50)).await;
    assert_eq!((foreign.rows.len(), foreign.next), (0, None));
    assert_eq!(
        lane.store
            .one_in_workspace(&foreign_workspace, &lane.fleet_id(), &created.schedule_id)
            .await
            .expect("foreign one"),
        None
    );
}

#[tokio::test]
async fn an_unreadable_enum_column_fails_loudly() {
    let lane = CronLane::open().await;
    let created = lane.create(NIGHTLY).await;

    let mut conn = lane.connection().await;
    for (column, statement) in [
        (
            "source",
            "UPDATE fleet.schedules SET source = $2 WHERE id = $1",
        ),
        (
            "desired_status",
            "UPDATE fleet.schedules SET desired_status = $2 WHERE id = $1",
        ),
    ] {
        sqlx::query(statement)
            .bind(&created.schedule_id)
            .bind("from-a-newer-build")
            .execute(&mut *conn)
            .await
            .expect("corrupt column");
        let err = lane
            .store
            .one(&lane.fleet_id(), &created.schedule_id)
            .await
            .expect_err("unreadable column refused");
        assert_eq!(err.code(), error_code::INTERNAL_DB_QUERY, "{column}");

        sqlx::query(
            "UPDATE fleet.schedules SET source = 'api', desired_status = 'active' WHERE id = $1",
        )
        .bind(&created.schedule_id)
        .execute(&mut *conn)
        .await
        .expect("restore row");
    }
}
