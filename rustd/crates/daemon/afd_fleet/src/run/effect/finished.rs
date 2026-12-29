//! Earlier finished tool calls for a turn taking over from prior runs.

use af_core::id::Uuid7;
use af_wire::run::EarlierCall;
use sqlx::PgConnection;

use crate::error::{Result, query};
use crate::run::history::{CallRow, call};
use crate::run::sql::effect as statement;
use crate::run::store::Runs;

const CONTEXT_FINISHED: &str = "read a turn's finished calls";

impl Runs {
    /// Every call another run of `turn` finished, oldest first: what `run`,
    /// taking the turn over, reconciles before it acts again.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn finished_calls(
        &self,
        fleet: &Uuid7,
        turn: &Uuid7,
        run: &Uuid7,
    ) -> Result<Vec<EarlierCall<'static>>> {
        let mut connection = self.pool().acquire().await?;
        Self::finished_calls_on(&mut connection, fleet, turn, run).await
    }

    /// As [`Self::finished_calls`], reusing a caller-held connection on the same pool.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub(crate) async fn finished_calls_on(
        connection: &mut PgConnection,
        fleet: &Uuid7,
        turn: &Uuid7,
        run: &Uuid7,
    ) -> Result<Vec<EarlierCall<'static>>> {
        let rows: Vec<CallRow> = sqlx::query_as(statement::SELECT_FINISHED_CALLS)
            .bind(fleet)
            .bind(turn)
            .bind(run)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_FINISHED))?;
        Ok(rows.into_iter().filter_map(call).collect())
    }
}
