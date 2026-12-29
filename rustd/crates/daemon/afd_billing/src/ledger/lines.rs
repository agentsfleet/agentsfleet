//! The usage log: priced lines written into `billing.usage_events`.

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgExecutor;

use super::{INSERT_LINES, INSERT_LINES_WITH_MAX_SEQ};
use crate::biller::{Attribution, Settlement};
use crate::error::{charge_overflow, query};
use crate::price::RatedLine;
use crate::{Nanos, Result};

/// What the statement was doing, for [`query`].
const CONTEXT_LOG: &str = "log usage lines";

/// Newly logged coding-request spend and the highest recorded model request
/// sequence for the run, returned from [`log_lines_with_max_seq`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoggedLines {
    /// Newly inserted coding-request cost (`kind = 'model'`), excluding runtime
    /// and duplicate lines.
    pub model_nanos: Nanos,
    /// Highest `seq` durably stored in `billing.usage_events` for this run with
    /// `kind = 'model'`, combining previously committed rows with newly
    /// inserted lines.
    pub max_model_seq: Option<u32>,
}

#[derive(sqlx::FromRow)]
struct LoggedLinesRow {
    model_nanos: i64,
    max_model_seq: Option<i64>,
}

/// Writes `settlement`'s lines on `executor`, charging each new one.
///
/// Called inside the WORK's transaction, so a run and what it cost commit or
/// roll back together. The insert debits the payer's wallet by the new lines'
/// cost and adds them to the daily rollups in the same statement (via the
/// `billing.usage_events_settle()` statement trigger). A line already logged under its
/// `(work, kind, seq)` is left as it is and charged nothing, so a retried
/// report lands and charges each line once.
/// Returns only newly inserted coding-request cost, excluding runtime and
/// decision lines. Task accounting can consume this exact delta
/// without rescanning history or assuming requests finish in sequence order.
///
/// # Errors
/// The statement would not run, or a row id could not be minted.
pub async fn log_lines<'e>(
    executor: impl PgExecutor<'e>,
    entropy: &Entropy,
    now: Timestamp,
    settlement: &Settlement,
) -> Result<Nanos> {
    if settlement.lines.is_empty() {
        return Ok(Nanos::ZERO);
    }
    let (ids, unpriced) = prepare_lines(entropy, now, settlement)?;
    let (model_nanos,): (i64,) = bind_lines(INSERT_LINES, ids, unpriced, settlement)
        .fetch_one(executor)
        .await
        .map_err(query(CONTEXT_LOG))?;
    Ok(Nanos::from_i64(model_nanos))
}

/// Writes `settlement`'s lines on `executor` and returns both newly inserted
/// model spend and the highest recorded model request `seq` for the run in one
/// SQL statement.
///
/// # Errors
/// The statement would not run, a row id could not be minted, or an unpriced
/// token count overflows `i64`.
pub async fn log_lines_with_max_seq<'e>(
    executor: impl PgExecutor<'e>,
    entropy: &Entropy,
    now: Timestamp,
    settlement: &Settlement,
) -> Result<LoggedLines> {
    let (ids, unpriced) = prepare_lines(entropy, now, settlement)?;
    let row: LoggedLinesRow = bind_lines(INSERT_LINES_WITH_MAX_SEQ, ids, unpriced, settlement)
        .fetch_one(executor)
        .await
        .map_err(query(CONTEXT_LOG))?;
    let max_model_seq = row
        .max_model_seq
        .map(|seq| u32::try_from(seq.max(0)).unwrap_or(u32::MAX));
    Ok(LoggedLines {
        model_nanos: Nanos::from_i64(row.model_nanos),
        max_model_seq,
    })
}

fn prepare_lines(
    entropy: &Entropy,
    now: Timestamp,
    settlement: &Settlement,
) -> Result<(Vec<Uuid7>, Vec<i64>)> {
    let ids = settlement
        .lines
        .iter()
        .map(|_line| Ok(entropy.uuid7(now)?))
        .collect::<Result<Vec<Uuid7>>>()?;
    let unpriced = settlement
        .lines
        .iter()
        .map(|line| i64::try_from(line.unpriced_tokens).map_err(|_overflow| charge_overflow()))
        .collect::<Result<Vec<i64>>>()?;
    Ok((ids, unpriced))
}

fn bind_lines<'a, O>(
    sql: &'static str,
    ids: Vec<Uuid7>,
    unpriced: Vec<i64>,
    settlement: &'a Settlement,
) -> sqlx::query::QueryAs<'a, sqlx::Postgres, O, sqlx::postgres::PgArguments>
where
    O: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow>,
{
    let Attribution::Fleet {
        fleet,
        fleet_name,
        turn_id,
    } = &settlement.attribution;
    let lines = &settlement.lines;
    sqlx::query_as(sql)
        .bind(ids)
        .bind(settlement.work.id())
        .bind(&settlement.payer.tenant)
        .bind(&settlement.payer.workspace)
        .bind(fleet)
        .bind(fleet_name.as_str())
        .bind(turn_id)
        .bind(&settlement.provider)
        .bind(&settlement.model)
        .bind(settlement.posture.as_str())
        .bind(column(lines, |line| i64::from(line.usage.seq)))
        .bind(column(lines, |line| line.usage.at.to_sqlx()))
        .bind(column(lines, |line| i64::from(line.usage.input_tokens)))
        .bind(column(lines, |line| {
            i64::from(line.usage.cached_input_tokens)
        }))
        .bind(column(lines, |line| {
            i64::from(line.usage.cache_write_tokens)
        }))
        .bind(column(lines, |line| {
            i64::from(line.usage.cache_write_5m_tokens)
        }))
        .bind(column(lines, |line| {
            i64::from(line.usage.cache_write_1h_tokens)
        }))
        .bind(column(lines, |line| i64::from(line.usage.output_tokens)))
        .bind(column(lines, |line| i64::from(line.usage.runtime_ms)))
        .bind(column(lines, |line| line.price.clone()))
        .bind(unpriced)
        .bind(column(lines, |line| line.charged.as_i64()))
        .bind(column(lines, |line| line.usage.kind.as_str()))
        .bind(af_wire::usage::LineKind::Model.as_str())
        .bind(af_wire::usage::LineKind::Runtime.as_str())
}

/// One column of `lines`, for an `unnest` bind.
fn column<T>(lines: &[RatedLine], field: impl Fn(&RatedLine) -> T) -> Vec<T> {
    lines.iter().map(field).collect()
}

#[cfg(test)]
mod tests {
    use af_core::id::{ENTROPY_LEN, Uuid7};
    use af_crypto::entropy::Entropy;
    use af_wire::usage::{LineKind, UsageLine};
    use jiff::Timestamp;

    use super::{log_lines, log_lines_with_max_seq};
    use crate::Nanos;
    use crate::biller::{Account, Attribution, Settlement, WorkKey};
    use crate::error::ErrorKind;
    use crate::price::RatedLine;
    use crate::rates::Posture;

    type Checked = Result<(), Box<dyn std::error::Error>>;

    /// A server nothing listens on: a statement sent here fails to connect.
    const NOWHERE: &str = "postgres://nobody@127.0.0.1:1/nowhere";

    /// A fleet run's settlement of `lines`, every identifier `id`.
    fn settlement(id: &Uuid7, lines: Vec<RatedLine>) -> Settlement {
        Settlement {
            work: WorkKey::FleetRun(id.clone()),
            payer: Account {
                tenant: id.clone(),
                workspace: id.clone(),
            },
            attribution: Attribution::Fleet {
                fleet: id.clone(),
                fleet_name: String::new(),
                turn_id: id.clone(),
            },
            provider: String::new(),
            model: String::new(),
            posture: Posture::Platform,
            lines,
        }
    }

    /// One model line carrying `unpriced_tokens`.
    const fn line(unpriced_tokens: u64) -> RatedLine {
        RatedLine {
            usage: UsageLine {
                kind: LineKind::Model,
                seq: 1,
                at: Timestamp::UNIX_EPOCH,
                input_tokens: 10,
                cached_input_tokens: 0,
                cache_write_tokens: 0,
                cache_write_5m_tokens: 0,
                cache_write_1h_tokens: 0,
                output_tokens: 5,
                runtime_ms: 0,
            },
            price: None,
            charged: Nanos::ZERO,
            unpriced_tokens,
        }
    }

    /// A settlement with no lines writes nothing, so it never reaches the
    /// datastore: against a server nothing listens on it still answers `Ok`.
    #[tokio::test]
    async fn a_settlement_with_no_lines_writes_nothing() -> Checked {
        let pool = sqlx::PgPool::connect_lazy(NOWHERE)?;
        let id = Uuid7::encode(Timestamp::UNIX_EPOCH, [1; ENTROPY_LEN])?;
        let logged = log_lines(
            &pool,
            &Entropy::new(),
            Timestamp::UNIX_EPOCH,
            &settlement(&id, Vec::new()),
        )
        .await;
        assert!(
            logged.is_ok(),
            "an empty settlement logs nothing: {logged:?}"
        );
        Ok(())
    }

    /// A line whose row id cannot be minted is refused before any statement:
    /// against a server nothing listens on, the refusal is the mint's.
    #[tokio::test]
    async fn a_line_whose_id_cannot_be_minted_is_refused_unsent() -> Checked {
        let pool = sqlx::PgPool::connect_lazy(NOWHERE)?;
        let id = Uuid7::encode(Timestamp::UNIX_EPOCH, [1; ENTROPY_LEN])?;
        let (entropy, control) = Entropy::new_mocked();
        control.fail_next();
        let refused = log_lines(
            &pool,
            &entropy,
            Timestamp::UNIX_EPOCH,
            &settlement(&id, vec![line(0)]),
        )
        .await
        .err()
        .ok_or("an unminted line is refused")?;
        assert!(
            matches!(refused.kind(), ErrorKind::Entropy { .. }),
            "{refused:?}"
        );
        assert_eq!(
            refused.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        Ok(())
    }

    /// Unpriced tokens past the column's range are refused before any
    /// statement, never wrapped into a negative count.
    #[tokio::test]
    async fn unpriced_tokens_past_the_column_range_are_refused_unsent() -> Checked {
        let pool = sqlx::PgPool::connect_lazy(NOWHERE)?;
        let id = Uuid7::encode(Timestamp::UNIX_EPOCH, [1; ENTROPY_LEN])?;
        let past = u64::try_from(i64::MAX)? + 1;
        let refused = log_lines(
            &pool,
            &Entropy::new(),
            Timestamp::UNIX_EPOCH,
            &settlement(&id, vec![line(past)]),
        )
        .await
        .err()
        .ok_or("an overflowing count is refused")?;
        assert!(
            matches!(refused.kind(), ErrorKind::ChargeOverflow),
            "{refused:?}"
        );
        let with_max_refused = log_lines_with_max_seq(
            &pool,
            &Entropy::new(),
            Timestamp::UNIX_EPOCH,
            &settlement(&id, vec![line(past)]),
        )
        .await
        .err()
        .ok_or("an overflowing count is refused by log_lines_with_max_seq")?;
        assert!(
            matches!(with_max_refused.kind(), ErrorKind::ChargeOverflow),
            "{with_max_refused:?}"
        );
        Ok(())
    }
}
