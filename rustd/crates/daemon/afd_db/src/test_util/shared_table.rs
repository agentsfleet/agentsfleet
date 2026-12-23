//! What a test does to a table the whole lane shares: put a trigger on it,
//! take it off, or hold it.
//!
//! Each needs a lock that a write to the table conflicts with, and a request
//! that waits for one makes every later write wait behind it. One slow test
//! with a transaction open on the table then stops the lane: the request waits
//! for that test, and the other tests for the request, until the API role's
//! two-second lock timeout fails them all. So a request here waits for
//! [`PATIENCE`] at most, gives way, and asks again.

use std::time::Duration;

use backon::{ConstantBuilder, Retryable as _};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection};

/// One advisory lock every change takes first.
///
/// Two `DROP TRIGGER`s on one table, run at once by two tests in the shared
/// lane, can deadlock each other; Postgres then aborts one, the trigger stays,
/// and the next test step meets a refusal it never asked for. Taking this
/// lock in the same transaction serialises the changes, so that cycle cannot
/// form. The value is arbitrary; only its being one value matters.
const ONE_AT_A_TIME: i64 = 0x6166_645f_6974;
/// Takes [`ONE_AT_A_TIME`] for the rest of the transaction.
const TAKE_TURN: &str = "SELECT pg_advisory_xact_lock($1)";
/// How long one request waits for the table. A write behind it waits no longer
/// than that, a twentieth of what the API role allows it.
const PATIENCE: &str = "SET LOCAL lock_timeout = '100ms'";
/// How long the writes that waited have the table to themselves.
const GIVES_WAY: Duration = Duration::from_millis(100);
/// How often a request is made: about half a minute of them, longer than any
/// test holds a row.
const REQUESTS: usize = 150;
/// Postgres ended the wait at the lock timeout.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// Applies `statements` in one transaction, as the owner `url` signs in.
///
/// They are the fixture's own: constant text and identifiers it minted.
///
/// # Errors
/// The owner cannot connect, a statement is refused, or the table was never
/// free.
pub async fn change(url: &str, statements: &[String]) -> sqlx::Result<()> {
    let request = || request_change(url, statements);
    request.retry(schedule()).when(gave_way).await
}

/// Asks once for what [`change`] does.
async fn request_change(url: &str, statements: &[String]) -> sqlx::Result<()> {
    let mut owner = PgConnection::connect(url).await?;
    let mut tx = owner.begin().await?;
    sqlx::query(TAKE_TURN)
        .bind(ONE_AT_A_TIME)
        .execute(&mut *tx)
        .await?;
    sqlx::query(PATIENCE).execute(&mut *tx).await?;
    for statement in statements {
        sqlx::query(AssertSqlSafe(statement.as_str()))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// Locks `table` against every read and write, until the connection this
/// answers with is closed.
///
/// # Errors
/// As [`change`].
pub async fn hold(url: &str, table: &'static str) -> sqlx::Result<PgConnection> {
    let request = || request_hold(url, table);
    request.retry(schedule()).when(gave_way).await
}

/// Asks once for what [`hold`] does.
async fn request_hold(url: &str, table: &'static str) -> sqlx::Result<PgConnection> {
    let mut owner = PgConnection::connect(url).await?;
    let lock = format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE");
    for statement in ["BEGIN", PATIENCE, &lock] {
        sqlx::query(AssertSqlSafe(statement))
            .execute(&mut owner)
            .await?;
    }
    Ok(owner)
}

/// When a request that gave way is made again.
fn schedule() -> ConstantBuilder {
    ConstantBuilder::default()
        .with_delay(GIVES_WAY)
        .with_max_times(REQUESTS)
}

/// Whether `failure` is a request that waited its [`PATIENCE`] out.
fn gave_way(failure: &sqlx::Error) -> bool {
    let answered = failure.as_database_error();
    answered.is_some_and(|answer| answer.code().as_deref() == Some(LOCK_NOT_AVAILABLE))
}
