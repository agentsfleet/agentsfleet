//! Mid-run usage lookup finds its one turn by primary key even at the fleet backlog limit.

use super::{relation_scans, run};
use crate::report_seed::Held;
use afd_fleet::run::sql::renew::ORIGINAL_REQUEST_OWNER as OWNER_SQL;
use sqlx::PgConnection;

const BACKLOG: &str = "INSERT INTO loops.active_turns \
    (id,thread_id,fleet_id,workspace_id,producer,producer_key,payload_digest,actor,kind,status, \
    request_json,created_at,updated_at) \
    SELECT uuidv7(),f.id,f.id,f.workspace_id,'steer','meter-plan-'||n,'fixture','fixture', \
    'chat','queued','{}',now(),now() FROM fleet.fleets f,generate_series(1,$2::integer) n \
    WHERE f.id=$1";
const PREPARE: &str = "PREPARE ledger_meter (uuid,uuid) AS ";

pub(super) async fn assert_point_lookups(connection: &mut PgConnection, held: &Held) {
    run(connection, super::FORCE_GENERIC).await;
    run(connection, &format!("{PREPARE}{OWNER_SQL}")).await;
    for size in [1250, 2500, 5000, 10_000] {
        run(connection, "SAVEPOINT meter_backlog").await;
        sqlx::query(BACKLOG)
            .bind(&held.fleet)
            .bind(size - 1)
            .execute(&mut *connection)
            .await
            .expect("per-fleet backlog");
        run(connection, "ANALYZE loops.active_turns").await;
        let plan = meter_plan(connection, held).await;
        assert_indexed_turn(&plan, size);
        run(connection, "ROLLBACK TO SAVEPOINT meter_backlog").await;
    }
    run(connection, "DEALLOCATE ledger_meter").await;
    run(connection, "ANALYZE loops.active_turns").await;
}

fn assert_indexed_turn(plan: &serde_json::Value, size: i32) {
    let scans: Vec<_> = relation_scans(plan, "active_turns")
        .into_iter()
        .filter(|node| {
            node["Node Type"]
                .as_str()
                .is_some_and(|kind| kind.ends_with("Scan"))
        })
        .collect();
    assert_eq!(scans.len(), 1, "the guard's inbox read: {plan}");
    let mut executed = 0;
    for scan in scans {
        assert_eq!(
            scan["Index Name"], "active_turns_pkey",
            "backlog {size}: {plan}"
        );
        assert!(
            scan["Index Cond"].as_str().is_some_and(|condition| {
                condition.contains("id =") && condition.contains("turn_id")
            }),
            "turn identity must bound the index: {plan}"
        );
        let loops = scan["Actual Loops"].as_u64().expect("scan loop count");
        let rows = scan["Actual Rows"].as_f64().expect("scan row count");
        assert!(loops <= 1 && rows <= 1.0, "backlog {size}: {plan}");
        executed += usize::from(loops == 1);
    }
    assert_eq!(executed, 1, "{plan}");
}

async fn meter_plan(connection: &mut PgConnection, held: &Held) -> serde_json::Value {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (ANALYZE, FORMAT JSON) EXECUTE ledger_meter ('{run}','{runner}')",
        run = held.run_key.as_str(),
        runner = held.runner.as_str(),
    )))
    .fetch_one(connection)
    .await
    .expect("prepared production metering plan")
}
