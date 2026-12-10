//! The datastore half of the end-to-end suite: what the loop left behind.
//!
//! Split from the suites by concern rather than by size (RULE FLL): every
//! function here reads a ROW through the pool the BOOTED daemon opened, so an
//! assertion sees what the request actually wrote rather than what a second
//! connection can see. The request half is `e2e_wire.rs`.
#![allow(
    dead_code,
    reason = "test support: shared by several test binaries, each using a subset"
)]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use sqlx::{AssertSqlSafe, Row as _};

use crate::e2e::Scenario;

/// Asserts that exactly the recorded columns are populated on the matched row.
///
/// Derived from `information_schema` rather than from a hand-listed set, so a
/// column a MIGRATION adds is caught too: a new column nothing writes shows up
/// as a shape the recorded list does not carry, and the person who added it
/// decides whether the statement should fill it. A hand-maintained list on both
/// sides would agree with itself forever.
pub(crate) async fn assert_shape(
    scene: &Scenario,
    table: &str,
    predicate: &str,
    bind: &Uuid7,
    recorded: &[&str],
) {
    let (schema, name) = table.split_once('.').expect("a qualified table name");
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");

    let columns = column_names(&mut connection, schema, name).await;
    assert!(
        !columns.is_empty(),
        "{table} has no columns — the migrations did not apply"
    );
    let row = matching_row(&mut connection, &columns, table, predicate, bind).await;
    let populated = populated_columns(&columns, &row);
    assert_eq!(
        populated, recorded,
        "{table}'s populated columns drifted from the recorded shape — a ported \
         statement stopped filling one, or a migration added one nothing writes"
    );
}

async fn column_names(
    connection: &mut sqlx::PgConnection,
    schema: &str,
    name: &str,
) -> Vec<String> {
    sqlx::query(
        "SELECT column_name FROM information_schema.columns
          WHERE table_schema = $1 AND table_name = $2
          ORDER BY ordinal_position",
    )
    .bind(schema)
    .bind(name)
    .fetch_all(connection)
    .await
    .expect("the catalogue read must scene")
    .into_iter()
    .map(|row| row.try_get::<String, _>(0).expect("a column name is text"))
    .collect()
}

async fn matching_row(
    connection: &mut sqlx::PgConnection,
    columns: &[String],
    table: &str,
    predicate: &str,
    bind: &Uuid7,
) -> sqlx::postgres::PgRow {
    let projection = columns
        .iter()
        .map(|column| format!("({column} IS NOT NULL)::text"))
        .collect::<Vec<_>>()
        .join(", ");
    let statement = AssertSqlSafe(format!(
        "SELECT {projection} FROM {table} WHERE {predicate} ORDER BY created_at, id LIMIT 1"
    ));
    sqlx::query(statement)
        .bind(bind)
        .fetch_optional(connection)
        .await
        .expect("the shape read must scene")
        .unwrap_or_else(|| panic!("{table} carries no row matching {predicate}"))
}

fn populated_columns<'a>(columns: &'a [String], row: &sqlx::postgres::PgRow) -> Vec<&'a str> {
    columns
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            row.try_get::<String, _>(*index)
                .expect("a boolean rendered as text")
                == "true"
        })
        .map(|(_, column)| column.as_str())
        .collect()
}

/// One column of a run row, as text.
pub(crate) async fn run_column(scene: &Scenario, run: &str, column: &str) -> Option<String> {
    let statement = AssertSqlSafe(format!(
        "SELECT {column}::text FROM exec.attempts WHERE id = $1"
    ));
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    let run = Uuid7::parse(run).expect("a run id the daemon answered is a canonical UUIDv7");
    sqlx::query(statement)
        .bind(&run)
        .fetch_optional(&mut *connection)
        .await
        .expect("the run read must scene")
        .map(|row| row.try_get(0).expect("the column must be readable as text"))
}

/// One column of the scenario fleet's event row, as text.
pub(crate) async fn event_column(scene: &Scenario, event: &Uuid7, column: &str) -> Option<String> {
    event_column_of(scene, &scene.fleet, event, column).await
}

/// One column of ANY fleet's event row, read over the scenario's pool.
///
/// The fleet is a parameter because a scenario can hold more than its own:
/// `integration_unreadable_config` seeds a neighbour it expects the daemon to
/// refuse, and the row proving that refusal is the neighbour's.
pub(crate) async fn event_column_of(
    scene: &Scenario,
    fleet: &Uuid7,
    event: &Uuid7,
    column: &str,
) -> Option<String> {
    let inbox_expr = match column {
        "answer_text" | "tool_calls" | "token_count" | "wall_ms" | "failure_reason"
        | "failure_detail" | "settled_at" => "NULL::text".to_owned(),
        _ => format!("{column}::text"),
    };
    let statement = AssertSqlSafe(format!(
        "SELECT {inbox_expr} FROM exec.inbox \
          WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL \
         UNION ALL \
         SELECT {column}::text FROM exec.messages \
          WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL"
    ));
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query(statement)
        .bind(fleet)
        .bind(event)
        .fetch_optional(&mut *connection)
        .await
        .expect("the event read must scene")
        .map(|row| row.try_get(0).expect("the column must be readable as text"))
}

/// The scenario tenant's settled balance, waiting for the booted daemon's
/// 2-second async settler when queued usage events exist for the tenant.
pub(crate) async fn balance(scene: &Scenario) -> Option<i64> {
    let _settled = tokio::time::timeout(std::time::Duration::from_secs(6), async {
        loop {
            let mut conn = scene
                .booted
                .database
                .acquire()
                .await
                .expect("a pooled connection");
            let pending: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM billing.usage_settlement_queue q \
                                 JOIN billing.usage_events e ON e.id = q.event_id \
                                WHERE e.tenant_id = $1)",
            )
            .bind(&scene.tenant)
            .fetch_one(&mut *conn)
            .await
            .expect("settlement queue read");
            if !pending {
                break;
            }
            drop(conn);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query("SELECT balance_nanos FROM billing.wallets WHERE tenant_id = $1")
        .bind(&scene.tenant)
        .fetch_optional(&mut *connection)
        .await
        .expect("the balance read must scene")
        .map(|row| row.try_get(0).expect("the balance is a bigint"))
}

/// How many usage lines the scenario's event has logged: one per slice that
/// measured something, the report's final slice among them.
pub(crate) async fn ledger_rows(scene: &Scenario) -> i64 {
    count_lines(
        scene,
        "SELECT count(*) FROM billing.usage_events WHERE turn_id = $1",
    )
    .await
}

/// The completion tokens the scenario's event's usage lines record.
pub(crate) async fn line_output_tokens(scene: &Scenario) -> i64 {
    count_lines(
        scene,
        "SELECT COALESCE(sum(output_token_count), 0)::bigint FROM billing.usage_events \
         WHERE turn_id = $1",
    )
    .await
}

/// One count over the scenario event's usage lines.
async fn count_lines(scene: &Scenario, statement: &'static str) -> i64 {
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query(statement)
        .bind(&scene.turn_id)
        .fetch_one(&mut *connection)
        .await
        .expect("the usage count must scene")
        .try_get(0)
        .expect("a count is a bigint")
}

/// How many run rows this scenario's runner holds on the fleet under test,
/// of any status.
///
/// Counted rather than read, because the claim is an ABSENCE: a gate that
/// refused after writing would leave exactly one row, and only a count can say
/// there is none. Scoped to the fleet, because the shared lane can hand this
/// runner a run on another scenario's fleet; see
/// `assert_no_run_for_fleet_under_test`.
pub(crate) async fn run_rows(scene: &Scenario) -> i64 {
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query("SELECT count(*) FROM exec.attempts WHERE runner_id = $1 AND fleet_id = $2")
        .bind(&scene.runner_id)
        .bind(&scene.fleet)
        .fetch_one(&mut *connection)
        .await
        .expect("the run count must scene")
        .try_get(0)
        .expect("a count is a bigint")
}
