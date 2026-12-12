//! Decision timing and target binding check. Wallet funding lives in `fund.rs`.

use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTaskSnapshot},
};

pub(super) const LOGICAL_SECONDS: f64 = 30.0;

pub(super) fn check(task: Option<&DurableTaskSnapshot>) -> Result<()> {
    task.ok_or(DurableTaskRefusal::InvalidTarget)?;
    Ok(())
}
