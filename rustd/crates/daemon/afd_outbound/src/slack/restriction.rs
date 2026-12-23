//! Per-fleet Slack access-restriction check before outbound posting.

use afd_connector::Provider;

use crate::delivery::Outgoing;
use crate::poster::Verdict;

use super::verdict::failed;

const REASON_ACCESS_RESTRICTED: &str = "fleet_access_restricted";
const REASON_RESTRICTION_CHECK_FAILED: &str = "slack_restriction_check_failed";
const NAMESPACE_VAULT: &str = "vault";
const CHECK_FLEET_RESTRICTED: &str = include_str!("sql/check_fleet_restricted.sql");

/// Returns `Err(Verdict::Permanent)` when `job.fleet_id` has an active vault
/// restriction on `slack`, or `Err(Verdict::Retryable)` on datastore outage.
pub(super) async fn check_unrestricted(
    database: Option<&afd_db::Db>,
    job: &Outgoing,
) -> Result<(), Verdict> {
    let Some(database) = database else {
        return Ok(());
    };
    let mut conn = database
        .acquire()
        .await
        .map_err(|_pool_err| failed(job, REASON_RESTRICTION_CHECK_FAILED, Verdict::Retryable))?;
    let restricted = sqlx::query_scalar::<_, bool>(CHECK_FLEET_RESTRICTED)
        .bind(&job.fleet_id)
        .bind(NAMESPACE_VAULT)
        .bind(Provider::Slack.id())
        .fetch_one(conn.as_mut())
        .await
        .map_err(|_query_err| failed(job, REASON_RESTRICTION_CHECK_FAILED, Verdict::Retryable))?;
    if restricted {
        return Err(failed(job, REASON_ACCESS_RESTRICTED, Verdict::Permanent));
    }
    Ok(())
}
