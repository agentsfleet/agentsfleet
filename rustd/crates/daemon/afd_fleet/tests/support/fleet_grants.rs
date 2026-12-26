//! Per-fleet checkout repositories, access restrictions, and network settings
//! for integration fixtures.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_api_wire::access::namespace;
use afd_db::test_util::{AccessRestrictionSeed, FleetRepositorySeed, InstallSeed};
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use serde_json::Value;

use crate::support::Fixtures;

/// The vault key for GitHub connections.
pub(crate) const GITHUB: &str = "github";

/// The provider an installation row names for GitHub.
const PROVIDER_GITHUB: &str = "github";

impl Fixtures {
    /// Configures a checkout repository on `fleet`.
    pub(crate) async fn add_repository(
        &self,
        fleet: &Uuid7,
        provider: &str,
        repository: &str,
        base_branch: Option<&str>,
    ) {
        let mut connection = self.database.acquire().await.expect("repo connection");
        let mut seed =
            FleetRepositorySeed::new(fleet, provider, repository).at(af_core::clock::now());
        if let Some(branch) = base_branch {
            seed = seed.base_branch(branch);
        }
        seed.insert(&mut *connection)
            .await
            .expect("the fleet repository inserts");
    }

    /// Explicitly restricts a vault resource (secret or connected app) on `fleet`.
    pub(crate) async fn restrict_vault(&self, fleet: &Uuid7, name: &str) -> Uuid7 {
        let mut connection = self
            .database
            .acquire()
            .await
            .expect("restriction connection");
        AccessRestrictionSeed::new(fleet, namespace::VAULT, name)
            .at(af_core::clock::now())
            .insert(&mut *connection)
            .await
            .expect("the vault access restriction inserts")
    }

    /// Opens or closes `fleet`'s network, as a person's patch does.
    pub(crate) async fn set_network(
        &self,
        fleet: &Uuid7,
        http_egress: &str,
        package_domains: bool,
    ) {
        let mut connection = self.database.acquire().await.expect("network connection");
        sqlx::query(
            "UPDATE fleet.fleets SET http_egress = $2, package_domains = $3, \
             resource_version = resource_version + 1, updated_at = now() WHERE id = $1",
        )
        .bind(fleet)
        .bind(http_egress)
        .bind(package_domains)
        .execute(&mut *connection)
        .await
        .expect("the fleet's network updates");
    }
}

impl Fixtures {
    /// Moves `fleet` onto `tenant_model_id` (`None` = platform default), as a
    /// person's model patch does.
    pub(crate) async fn set_model(&self, fleet: &Uuid7, tenant_model_id: Option<&Uuid7>) {
        let mut connection = self.database.acquire().await.expect("model connection");
        sqlx::query(
            "UPDATE fleet.fleets SET tenant_model_id = $2, resource_version = resource_version + 1, \
             updated_at = now() WHERE id = $1",
        )
        .bind(fleet)
        .bind(tenant_model_id)
        .execute(&mut *connection)
        .await
        .expect("the fleet's model updates");
    }
}

impl Fixtures {
    /// Resolves the organization (`tenant_id`) owning `workspace`.
    pub(crate) async fn tenant_of(&self, workspace: &Uuid7) -> Uuid7 {
        sqlx::query_scalar::<_, Uuid7>("SELECT tenant_id FROM identity.workspaces WHERE id = $1")
            .bind(workspace)
            .fetch_one(&mut *self.database.acquire().await.expect("a connection"))
            .await
            .expect("workspace must belong to a tenant")
    }

    /// Connects GitHub to `workspace`'s organization, as the App install leaves
    /// it: the on-demand handle in `vault.tenant_secrets` and a fresh
    /// installation mapped to the organization.
    pub(crate) async fn connect_github(&self, workspace: &Uuid7) {
        let mut bytes = [0u8; 4];
        Entropy::new()
            .fill(&mut bytes)
            .expect("the host provides entropy");
        let installation = u32::from_be_bytes(bytes).to_string();
        let handle = serde_json::json!({"integration": GITHUB, "installation_id": installation});
        self.store_secret_kind(workspace, GITHUB, Kind::Connection, &handle)
            .await;
        let tenant = self.tenant_of(workspace).await;
        InstallSeed::new(PROVIDER_GITHUB, &installation, &tenant)
            .insert(&mut *self.database.acquire().await.expect("a connection"))
            .await
            .expect("the installation maps to the organization");
    }

    /// Seals `body` as a `custom_secret` under `name` in `workspace`'s vault.
    /// Automatically attaches a default fixture `"host"` when the test omitted one.
    pub(crate) async fn store_secret(&self, workspace: &Uuid7, name: &str, body: &Value) {
        let mut with_host = body.clone();
        if let Some(obj) = with_host.as_object_mut()
            && !obj.contains_key("host")
        {
            obj.insert("host".to_owned(), serde_json::json!("api.fixture.test"));
        }
        self.store_secret_kind(workspace, name, Kind::CustomSecret, &with_host)
            .await;
    }

    /// Seals `body` with an explicit [`Kind`] under `name`.
    /// Organization-scoped kinds (`Connection`, `McpToken`) seal into `vault.tenant_secrets`;
    /// workspace-scoped kinds seal into `vault.secrets`.
    pub(crate) async fn store_secret_kind(
        &self,
        workspace: &Uuid7,
        name: &str,
        kind: Kind,
        body: &Value,
    ) {
        let raw = serde_json::value::RawValue::from_string(body.to_string()).expect("a JSON body");
        let vault = Vault::new(
            self.database.clone(),
            Arc::new(Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("the lane key")),
            Entropy::new(),
        );
        let parsed = SecretBody::parse(&raw, kind).expect("a secret object");
        if matches!(kind, Kind::Connection | Kind::McpToken) {
            let tenant = self.tenant_of(workspace).await;
            vault
                .tenant_upsert(&tenant, name, &parsed, self.enrolled_at())
                .await
                .expect("the organization secret is stored");
            return;
        }
        vault
            .create(
                workspace,
                &SecretName::parse(name).expect("a vault name"),
                &parsed,
                self.enrolled_at(),
            )
            .await
            .expect("the secret is stored");
    }
}
