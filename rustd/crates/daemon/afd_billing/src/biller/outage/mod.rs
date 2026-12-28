//! What work does when its biller cannot answer.

use super::{Account, Ask, Balance, Biller, Funds};
use crate::Result;

/// Any [`Biller`], admitting work whose funds check it cannot answer.
///
/// The work runs and its lines are logged and charged as it writes them:
/// early adoption favours the optimistic path, so an outage does not stop a
/// fleet that is otherwise healthy. Only `check` gates work, so only `check` is
/// changed.
#[derive(Debug)]
pub struct FailOpen<B> {
    inner: B,
}

impl<B> FailOpen<B> {
    /// `inner`, admitting work when it cannot reach its datastore.
    #[must_use]
    pub const fn new(inner: B) -> Self {
        Self { inner }
    }
}

fn admit_unanswered(ask: &Ask, answer: Result<Funds>) -> Result<Funds> {
    match answer {
        Err(fault) if fault.is_unanswered() => {
            // Bound first: the macro repeats its field expressions.
            let (error_code, work_type, work_id) = (
                fault.code().as_str(),
                ask.work.work_type(),
                ask.work.id().as_str(),
            );
            tracing::warn!(
                error = %fault,
                error_code,
                work_type,
                work_id,
                event = "billing_check_unconfirmed",
                "the biller could not answer; the work runs and is charged as it logs"
            );
            Ok(Funds::Unconfirmed)
        }
        other => other,
    }
}

#[async_trait::async_trait]
impl<B: Biller> Biller for FailOpen<B> {
    async fn check(&self, ask: &Ask) -> Result<Funds> {
        admit_unanswered(ask, self.inner.check(ask).await)
    }

    fn uses_pool(&self, pool: &afd_db::Db) -> bool {
        self.inner.uses_pool(pool)
    }

    async fn check_on(&self, connection: &mut sqlx::PgConnection, ask: &Ask) -> Result<Funds> {
        admit_unanswered(ask, self.inner.check_on(connection, ask).await)
    }

    async fn balance(&self, payer: &Account) -> Result<Balance> {
        self.inner.balance(payer).await
    }
}

#[cfg(all(test, feature = "test-util"))]
mod tests;
