//! Bound connected reads as well as pool acquisition; preserve healthy pooling.

use std::time::Duration;

use afd_db::Db;
use sqlx::{
    FromRow, Postgres,
    postgres::{PgArguments, PgRow},
    query::QueryAs,
};
use tokio::time::{Instant, timeout_at};

use crate::error::{Result, query};

/// Includes acquisition and rows.
///
/// Kept: a stalled read otherwise holds its pool permit forever (`tests/integration_durable_tasks/read_deadline.rs`).
pub(super) const READ_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) async fn rows<R>(
    database: &Db,
    statement: QueryAs<'_, Postgres, R, PgArguments>,
    context: &'static str,
    timeout: Duration,
) -> Result<Vec<R>>
where
    R: for<'row> FromRow<'row, PgRow> + Send + Unpin,
{
    let deadline = Instant::now() + timeout;
    let mut connection = timeout_at(deadline, database.acquire()).await??;
    // No transaction: every statement here is a read, and a read sees its own
    // snapshot whether or not one is open, so opening one only adds two round trips.
    let result = timeout_at(deadline, async {
        statement
            .fetch_all(&mut *connection)
            .await
            .map_err(query(context))
    })
    .await;
    match result {
        Ok(answer) => answer,
        Err(source) => {
            // The wire state is unknown. Drop the raw socket and release its
            // pool permit instead of returning a busy connection for reuse.
            drop(connection.detach());
            Err(source.into())
        }
    }
}
