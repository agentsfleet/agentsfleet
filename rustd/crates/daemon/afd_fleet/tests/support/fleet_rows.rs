//! Reading and ageing one row of any table the run suites touch.
//!
//! Split from `fleet_fixtures.rs` at the file cap. Every column read and every
//! ageing write here goes through [`Row`], so a table's name and key are
//! spelled once.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::usage::LineKind;
use jiff::Timestamp;
use sqlx::AssertSqlSafe;

use crate::support::Fixtures;

/// Far enough to put any deadline an assignment, an issue or a renewal wrote behind
/// the database clock: each lies at most one run lifetime ahead of it.
pub(crate) const LAPSE: std::time::Duration = afd_runner::timing::RUN_TTL.saturating_mul(2);

/// One row a test reads a column of, or ages: the table it lives in and the
/// key that names it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Row<'a> {
    /// A `runner.runners` row, by runner id.
    Runner(&'a Uuid7),
    /// A `loops.runs` row, by run id.
    Run(&'a Uuid7),
    /// A fleet's `loops.threads` row, by fleet id.
    Thread(&'a Uuid7),
    /// A warm-parked sandbox row in `runner.parks`, by lane (fleet) id.
    Park(&'a Uuid7),
    /// A `thread.turns` row, by its id, which is the logical event id.
    Turn(&'a Uuid7),
    /// A fleet's opened `thread.turns` row, its event, by fleet id and turn
    /// id. The answer column is `answer_text`.
    Event(&'a Uuid7, &'a Uuid7),
    /// The event's `runtime` usage line, for a run that billed one slice.
    RuntimeLine(&'a Uuid7),
}

/// The second key a two-key predicate reads.
#[derive(Debug, Clone, Copy)]
enum Second<'a> {
    /// An identifier, bound as a `uuid`.
    Id(&'a Uuid7),
    /// A usage line's kind, bound as the text `LineKind` spells it.
    Kind(LineKind),
}

impl Second<'_> {
    /// How many parameters this key binds.
    const fn params(self) -> usize {
        match self {
            Self::Id(_) | Self::Kind(_) => 1,
        }
    }
}

impl<'a> Row<'a> {
    /// The table, the predicate that finds the row, and its keys: the first
    /// always, the second only for a two-key predicate.
    const fn locate(self) -> (&'static str, &'static str, &'a Uuid7, Option<Second<'a>>) {
        match self {
            Self::Runner(id) => ("runner.runners", "id = $1", id, None),
            Self::Run(id) => ("loops.runs", "id = $1", id, None),
            Self::Thread(id) => ("loops.threads", "id = $1", id, None),
            Self::Park(id) => ("runner.parks", "thread_id = $1", id, None),
            Self::Turn(id) => ("loops.active_turns", "id = $1", id, None),
            Self::Event(fleet, event) => (
                "loops.active_turns",
                "fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL",
                fleet,
                Some(Second::Id(event)),
            ),
            // The kind is bound from `LineKind`; a line number is unique only
            // within its kind.
            Self::RuntimeLine(event) => (
                "billing.usage_events",
                "turn_id = $1 AND kind = $2",
                event,
                Some(Second::Kind(LineKind::Runtime)),
            ),
        }
    }
}

impl Fixtures {
    /// One column of `row`, as text; `None` for no row or a NULL.
    ///
    /// For text, integer and boolean columns, compared as the stored spelling.
    /// An instant is read through [`Fixtures::instant`] instead.
    pub(crate) async fn text(&self, row: Row<'_>, column: &str) -> Option<String> {
        self.cell::<String>(row, &format!("{column}::text")).await
    }

    /// One timestamp column of `row`, decoded; `None` for no row or a NULL.
    pub(crate) async fn instant(&self, row: Row<'_>, column: &str) -> Option<Timestamp> {
        self.cell::<jiff_sqlx::Timestamp>(row, column)
            .await
            .map(jiff_sqlx::Timestamp::to_jiff)
    }

    /// One column of `row`, decoded as `T`; `None` for no row or a NULL.
    pub(crate) async fn value<T>(&self, row: Row<'_>, column: &str) -> Option<T>
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        self.cell(row, column).await
    }

    async fn cell<T>(&self, row: Row<'_>, expression: &str) -> Option<T>
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        let (table, predicate, first, second) = row.locate();
        let sql = if matches!(row, Row::Turn(_) | Row::Event(_, _)) {
            let col = expression.strip_suffix("::text").unwrap_or(expression);
            let msg_expr = if col == "updated_at" {
                expression.replacen("updated_at", "settled_at", 1)
            } else {
                expression.to_owned()
            };
            if matches!(
                col,
                "answer_text"
                    | "tool_calls"
                    | "token_count"
                    | "wall_ms"
                    | "failure_reason"
                    | "failure_detail"
                    | "settled_at"
            ) {
                format!("SELECT {msg_expr} FROM loops.done_turns WHERE {predicate}")
            } else {
                format!(
                    "SELECT {expression} FROM loops.active_turns WHERE {predicate} \
                     UNION ALL \
                     SELECT {msg_expr} FROM loops.done_turns WHERE {predicate}"
                )
            }
        } else {
            format!("SELECT {expression} FROM {table} WHERE {predicate}")
        };
        let statement = AssertSqlSafe(sql);
        let query = sqlx::query_scalar::<_, Option<T>>(statement).bind(first);
        let query = match second {
            Some(Second::Id(id)) => query.bind(id),
            Some(Second::Kind(kind)) => query.bind(kind.as_str()),
            None => query,
        };
        let mut connection = self.database.acquire().await.expect("a pooled connection");
        query
            .fetch_optional(&mut *connection)
            .await
            .expect("the column read must run")
            .flatten()
    }

    /// Moves one timestamp column of `row` back by `by`, as that much time
    /// passing would have.
    ///
    /// Every deadline the code under test checks is read on the database's
    /// clock, so a test reaches a lapsed run, an expired park, a silent
    /// runner or a run at its hard cap by ageing the row it reads, never by
    /// handing the code a future instant.
    pub(crate) async fn age(&self, row: Row<'_>, column: &str, by: std::time::Duration) {
        let mut connection = self.database.acquire().await.expect("a pooled connection");
        age_on(&mut connection, row, column, by).await;
    }
}

impl Fixtures {
    /// Lapses both deadlines a holder that stopped renewing leaves behind: its
    /// run's and its fleet's thread's.
    pub(crate) async fn lapse_holder(&self, run: &Uuid7, fleet: &Uuid7) {
        self.age(Row::Run(run), "run_expires_at", LAPSE).await;
        self.age(Row::Thread(fleet), "run_expires_at", LAPSE).await;
    }
}

/// [`Fixtures::age`], on a connection the caller holds: for a test that ages a
/// row inside the transaction already locking it.
pub(crate) async fn age_on(
    connection: &mut sqlx::PgConnection,
    row: Row<'_>,
    column: &str,
    by: std::time::Duration,
) {
    let (table, predicate, first, second) = row.locate();
    let statement = AssertSqlSafe(format!(
        "UPDATE {table} SET {column} = {column} - ${shift}::interval WHERE {predicate}",
        shift = 2 + second.map_or(0, Second::params)
    ));
    let query = sqlx::query(statement).bind(first);
    let query = match second {
        Some(Second::Id(id)) => query.bind(id),
        Some(Second::Kind(kind)) => query.bind(kind.as_str()),
        None => query,
    };
    let aged = query
        .bind(by)
        .execute(&mut *connection)
        .await
        .expect("the ageing write must run");
    assert_eq!(
        aged.rows_affected(),
        1,
        "ageing {column} needs exactly one {table} row"
    );
}
