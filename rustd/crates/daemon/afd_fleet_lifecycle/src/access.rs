//! Which runnable fleets in a workspace explicitly restricted each vault secret
//! or connected app, read directly from `fleet.access_restrictions`.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_state::FleetStatus;

use crate::error::{self, Result};
use crate::{Fleets, sql};

const CONTEXT_ACCESS: &str = "read secret access restrictions by fleet";

/// One fleet that explicitly restricted a workspace secret or app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFleet {
    /// The fleet's identifier.
    pub id: Uuid7,
    /// Its current name.
    pub name: String,
}

/// Secret/app name to the active fleets that restricted it, ordered by name.
/// Unrestricted secrets have no entry.
pub type SecretAccess = BTreeMap<String, Vec<SecretFleet>>;

#[derive(sqlx::FromRow)]
struct Row {
    secret_name: String,
    fleet_id: Uuid7,
    fleet_name: String,
}

impl Fleets {
    /// Every vault resource name that active fleets in `workspace` explicitly
    /// restricted, mapped to those fleets.
    ///
    /// One statement for the whole workspace (`O(restrictions)`).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn secret_restrictions(&self, workspace: &Uuid7) -> Result<SecretAccess> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<Row> = sqlx::query_as(sql::SELECT_SECRET_ACCESS)
            .bind(workspace)
            .bind(FleetStatus::Active.as_str())
            .bind(namespace::VAULT)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_ACCESS))?;
        Ok(rows
            .into_iter()
            .fold(SecretAccess::new(), |mut restricted, row| {
                restricted
                    .entry(row.secret_name)
                    .or_default()
                    .push(SecretFleet {
                        id: row.fleet_id,
                        name: row.fleet_name,
                    });
                restricted
            }))
    }
}
