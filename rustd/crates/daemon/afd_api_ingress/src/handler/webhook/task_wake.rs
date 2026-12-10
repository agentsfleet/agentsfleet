//! A finished check on the head a durable task waits on wakes that task.
//!
//! Matched before the investigation rules, and independent of them: a task's
//! wait is woken by any finished result on its exact head, including a check
//! no fleet subscribed to and a repair branch's own run, while a fleet's
//! investigation still follows [`super::github::Policy`].

use std::sync::Arc;

use af_core::id::Uuid7;
use afd_fleet::durable_task::DurableTaskCheck;

use super::github;
use crate::handler::Refusal;
use crate::services::IngressPlane;

/// The scoped event a failed wake is logged under.
const EVENT_WAKE: &str = "app_ingress_task_wake_failed";

/// Wakes the tasks in `workspace` waiting on the delivery's finished head.
///
/// A wake that fails fails the delivery, as a failed append does, so a manual
/// redelivery repeats it; the body's replay key, the one the fleets' appends
/// claim, keeps that redelivery to one wake.
///
/// # Errors
/// The durable-task owner's refusal, rendered for [`EVENT_WAKE`].
pub(super) async fn wake<D: IngressPlane>(
    services: &Arc<D>,
    workspace: &Uuid7,
    installation: u64,
    delivery: &github::Delivery,
    body: &[u8],
) -> Result<(), Refusal> {
    let (Some(head), Some(repository_id)) = (delivery.finished_head(), delivery.repository_id())
    else {
        return Ok(());
    };
    let event_id = afd_ingress::replay_id(body);
    let check = DurableTaskCheck {
        workspace_id: workspace,
        installation_id: installation,
        repository_id,
        head,
        delivery: &event_id,
        check: delivery.delivered_check(),
    };
    let woken = services
        .tasks()
        .wake_on_check(&check)
        .await
        .map_err(Refusal::at(EVENT_WAKE))?;
    if woken > 0 {
        tracing::info!(event = "app_ingress_task_woken", woken);
    }
    Ok(())
}
