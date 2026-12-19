//! The usage log: priced lines written into `billing.usage_events`.

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgExecutor;

use super::INSERT_LINES;
use crate::biller::{Attribution, Settlement};
use crate::error::{charge_overflow, query};
use crate::price::RatedLine;
use crate::{Nanos, Result};

/// What the statement was doing, for [`query`].
const CONTEXT_LOG: &str = "log usage lines";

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
    let cols = LineColumns::build(&settlement.lines, entropy, now)?;
    let Attribution::Fleet {
        fleet,
        fleet_name,
        turn_id,
    } = &settlement.attribution;
    let model_nanos: i64 = sqlx::query_scalar(INSERT_LINES)
        .bind(cols.ids)
        .bind(settlement.work.id())
        .bind(&settlement.payer.tenant)
        .bind(&settlement.payer.workspace)
        .bind(fleet)
        .bind(fleet_name.as_str())
        .bind(turn_id)
        .bind(&settlement.provider)
        .bind(&settlement.model)
        .bind(settlement.posture.as_str())
        .bind(cols.seq)
        .bind(cols.at)
        .bind(cols.input_tokens)
        .bind(cols.cached_input_tokens)
        .bind(cols.cache_write_tokens)
        .bind(cols.cache_write_5m_tokens)
        .bind(cols.cache_write_1h_tokens)
        .bind(cols.output_tokens)
        .bind(cols.runtime_ms)
        .bind(cols.price)
        .bind(cols.unpriced)
        .bind(cols.charged)
        .bind(cols.kind)
        .bind(af_wire::usage::LineKind::Model.as_str())
        .bind(af_wire::usage::LineKind::Runtime.as_str())
        .fetch_one(executor)
        .await
        .map_err(query(CONTEXT_LOG))?;
    Ok(Nanos::from_i64(model_nanos))
}

struct LineColumns<'a> {
    ids: Vec<Uuid7>,
    seq: Vec<i64>,
    at: Vec<jiff_sqlx::Timestamp>,
    input_tokens: Vec<i64>,
    cached_input_tokens: Vec<i64>,
    cache_write_tokens: Vec<i64>,
    cache_write_5m_tokens: Vec<i64>,
    cache_write_1h_tokens: Vec<i64>,
    output_tokens: Vec<i64>,
    runtime_ms: Vec<i64>,
    price: Vec<Option<Uuid7>>,
    unpriced: Vec<i64>,
    charged: Vec<i64>,
    kind: Vec<&'a str>,
}

impl<'a> LineColumns<'a> {
    fn build(lines: &'a [RatedLine], entropy: &Entropy, now: Timestamp) -> Result<Self> {
        let len = lines.len();
        let mut cols = Self {
            ids: Vec::with_capacity(len),
            seq: Vec::with_capacity(len),
            at: Vec::with_capacity(len),
            input_tokens: Vec::with_capacity(len),
            cached_input_tokens: Vec::with_capacity(len),
            cache_write_tokens: Vec::with_capacity(len),
            cache_write_5m_tokens: Vec::with_capacity(len),
            cache_write_1h_tokens: Vec::with_capacity(len),
            output_tokens: Vec::with_capacity(len),
            runtime_ms: Vec::with_capacity(len),
            price: Vec::with_capacity(len),
            unpriced: Vec::with_capacity(len),
            charged: Vec::with_capacity(len),
            kind: Vec::with_capacity(len),
        };
        let mut total_charged = 0_i64;
        for line in lines {
            let nanos = line.charged.as_i64();
            if nanos < 0 {
                return Err(charge_overflow());
            }
            total_charged = total_charged
                .checked_add(nanos)
                .ok_or_else(charge_overflow)?;
            let unpriced =
                i64::try_from(line.unpriced_tokens).map_err(|_overflow| charge_overflow())?;
            cols.ids.push(entropy.uuid7(now)?);
            cols.seq.push(i64::from(line.usage.seq));
            cols.at.push(line.usage.at.to_sqlx());
            cols.input_tokens.push(i64::from(line.usage.input_tokens));
            cols.cached_input_tokens
                .push(i64::from(line.usage.cached_input_tokens));
            cols.cache_write_tokens
                .push(i64::from(line.usage.cache_write_tokens));
            cols.cache_write_5m_tokens
                .push(i64::from(line.usage.cache_write_5m_tokens));
            cols.cache_write_1h_tokens
                .push(i64::from(line.usage.cache_write_1h_tokens));
            cols.output_tokens.push(i64::from(line.usage.output_tokens));
            cols.runtime_ms.push(i64::from(line.usage.runtime_ms));
            cols.price.push(line.price.clone());
            cols.unpriced.push(unpriced);
            cols.charged.push(nanos);
            cols.kind.push(line.usage.kind.as_str());
        }
        Ok(cols)
    }
}

#[cfg(test)]
mod tests {
    use af_core::id::{ENTROPY_LEN, Uuid7};
    use af_crypto::entropy::Entropy;
    use af_wire::usage::{LineKind, UsageLine};
    use jiff::Timestamp;

    use super::log_lines;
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
        Ok(())
    }
}
