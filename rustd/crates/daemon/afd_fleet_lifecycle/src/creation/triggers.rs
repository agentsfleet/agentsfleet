//! A fleet's trigger rows as a member of its workspace lists and removes them.
//! The rows are `afd_ingress`'s; this checks the person and the fleet first.

use af_core::id::Uuid7;
use afd_ingress::trigger::{CHANGED_BY_PERSON, EVENT_TRIGGER_CHANGED, TriggerRow, list, remove_on};
use sqlx::Connection as _;

use super::Creations;
use crate::{Access, Result, error::query, person};

const CONTEXT: &str = "read or change a fleet's triggers";

impl Creations {
    /// `fleet`'s triggers as a member of its workspace reads them.
    ///
    /// # Errors
    /// A caller who is not a current member, a fleet outside the workspace,
    /// and datastore failures.
    pub async fn triggers(&self, access: Access<'_>, fleet: &Uuid7) -> Result<Vec<TriggerRow>> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        person::unlocked(&mut tx, access).await?;
        crate::creation::exists(&mut tx, access.workspace, fleet).await?;
        let rows = list(&mut tx, access.workspace, fleet).await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        Ok(rows)
    }

    /// Removes one of `fleet`'s triggers for a member of its workspace;
    /// `false` when the fleet holds no such trigger.
    ///
    /// # Errors
    /// A caller who is not a current member, a fleet outside the workspace,
    /// and datastore failures.
    pub async fn remove_trigger(
        &self,
        access: Access<'_>,
        fleet: &Uuid7,
        trigger: &Uuid7,
    ) -> Result<bool> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT))?;
        person::current(&mut tx, access).await?;
        crate::creation::exists(&mut tx, access.workspace, fleet).await?;
        let removed = remove_on(&mut tx, access.workspace, fleet, trigger).await?;
        tx.commit().await.map_err(query(CONTEXT))?;
        if let Some(kind) = removed {
            let (event, fleet_id, kind, by) = (
                EVENT_TRIGGER_CHANGED,
                fleet.as_str(),
                kind.as_str(),
                CHANGED_BY_PERSON,
            );
            tracing::info!(event, fleet_id, kind, by, change = "removed");
        }
        Ok(removed.is_some())
    }
}
