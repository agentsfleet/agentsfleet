//! The accounts a caller holds, which is what the workspace list walks.
//!
//! A person's own account, plus every account an accepted invite made them a
//! member of — the same set whether they signed in through a browser, a
//! terminal or an API key, because the access check gives each the same reach.

use af_core::id::Uuid7;
use afd_auth::principal::{Person, PersonCredential};

use super::Workspaces;
use super::access::{ROLE_OWNER, Role};
use crate::sql::workspace as sql;
use crate::{Result, error};

/// The context a failed account read reports under.
const CONTEXT_ACCOUNTS: &str = "list held accounts";

/// One account a caller holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The account's tenant.
    pub tenant: Uuid7,
    /// The caller's role in it.
    pub role: Role,
    /// What a person calls the account: its owner's display name, or the
    /// account's own name when the owner has none.
    pub owner_name: String,
}

/// Every account a caller holds, and which one is their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accounts {
    /// The caller's own account, the one they act in when nothing else says.
    pub home: Uuid7,
    /// Each account held, the caller's own included when its row exists.
    pub held: Vec<Account>,
}

impl Accounts {
    /// The tenants to walk, in the order they were read, borrowed for the
    /// page statement's array bind.
    #[must_use]
    pub fn tenants(&self) -> Vec<&Uuid7> {
        self.held.iter().map(|account| &account.tenant).collect()
    }

    /// The held account `tenant` names, when it is one of them.
    #[must_use]
    pub fn get(&self, tenant: &Uuid7) -> Option<&Account> {
        self.held.iter().find(|account| account.tenant == *tenant)
    }
}

impl Workspaces {
    /// The accounts `person` holds, or `None` when they have no memberships.
    ///
    /// A person, not a principal: a runner holds no account, and taking the
    /// type that cannot be one keeps callers honest.
    ///
    /// # Errors
    /// Refuses a browser session that outlived its user. Reports datastore
    /// failures and stored values this build cannot read.
    pub async fn accounts_of(&self, person: &Person) -> Result<Option<Accounts>> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<AccountRow> = sqlx::query_as(sql::SELECT_SUBJECT_ACCOUNTS)
            .bind(person.subject().as_str())
            .bind(ROLE_OWNER)
            .fetch_all(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_ACCOUNTS))?;
        let Some(first) = rows.first() else {
            if matches!(person.credential(), PersonCredential::SessionToken { .. }) {
                return Err(error::workspace_tenant_vanished());
            }
            return Ok(None);
        };
        let home = first.home_tenant_id.clone();
        let mut held = Vec::with_capacity(rows.len());
        for row in rows {
            let (Some(tenant), Some(role), Some(owner_name)) =
                (row.tenant_id, row.role, row.owner_name)
            else {
                // The left join preserves the user after their last membership is removed.
                return Ok(None);
            };
            held.push(Account {
                tenant,
                role: Role::parse(&role)?,
                owner_name,
            });
        }
        Ok(Some(Accounts { home, held }))
    }
}

/// One held account's row: the access columns, the account's name, and the
/// caller's own account, repeated on every row.
#[derive(Debug, sqlx::FromRow)]
struct AccountRow {
    tenant_id: Option<Uuid7>,
    role: Option<String>,
    owner_name: Option<String>,
    home_tenant_id: Uuid7,
}
