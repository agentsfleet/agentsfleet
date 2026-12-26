//! Decision timing and target binding check. Wallet funding lives in `fund.rs`.

use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTaskSnapshot},
};

/// One goal check's time, its retries included, as `sql/issue.sql` binds it.
pub(super) const LOGICAL_SECONDS: f64 = af_wire::durable_task::DECISION_TIME.as_secs_f64();

pub(super) fn check(task: Option<&DurableTaskSnapshot>) -> Result<()> {
    task.ok_or(DurableTaskRefusal::InvalidTarget)?;
    Ok(())
}
