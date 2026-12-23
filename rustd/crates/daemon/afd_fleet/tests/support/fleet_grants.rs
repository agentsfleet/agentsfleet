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

    /// Explicitly restricts an MCP server slug on `fleet`.
    #[expect(dead_code, reason = "helper for MCP restriction fixtures")]
    pub(crate) async fn restrict_mcp(&self, fleet: &Uuid7, slug: &str) -> Uuid7 {
        let mut connection = self
            .database
            .acquire()
            .await
            .expect("restriction connection");
        AccessRestrictionSeed::new(fleet, namespace::MCP, slug)
            .at(af_core::clock::now())
            .insert(&mut *connection)
            .await
            .expect("the MCP access restriction inserts")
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
    /// Connects GitHub to `workspace`, as the App install leaves it: the
    /// on-demand handle in its vault and a fresh installation mapped to it.
    /// An access request for GitHub is refused without both, so an approved
    /// GitHub grant always has them.
    pub(crate) async fn connect_github(&self, workspace: &Uuid7) {
        let mut bytes = [0u8; 4];
        Entropy::new()
            .fill(&mut bytes)
            .expect("the host provides entropy");
        let installation = u32::from_be_bytes(bytes).to_string();
        let handle = serde_json::json!({"integration": GITHUB, "installation_id": installation});
        self.store_secret_kind(workspace, GITHUB, Kind::Connection, &handle)
            .await;
        InstallSeed::new(PROVIDER_GITHUB, &installation, workspace)
            .insert(&mut *self.database.acquire().await.expect("a connection"))
            .await
            .expect("the installation maps to the workspace");
    }

    /// Seals `body` as a `custom_secret` under `name` in `workspace`'s vault.
    pub(crate) async fn store_secret(&self, workspace: &Uuid7, name: &str, body: &Value) {
        self.store_secret_kind(workspace, name, Kind::CustomSecret, body)
            .await;
    }

    /// Seals `body` with an explicit [`Kind`] under `name` in `workspace`'s vault.
    pub(crate) async fn store_secret_kind(
        &self,
        workspace: &Uuid7,
        name: &str,
        kind: Kind,
        body: &Value,
    ) {
        let raw = serde_json::value::RawValue::from_string(body.to_string()).expect("a JSON body");
        Vault::new(
            self.database.clone(),
            Arc::new(Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("the lane key")),
            Entropy::new(),
        )
        .create(
            workspace,
            &SecretName::parse(name).expect("a vault name"),
            &SecretBody::parse(&raw, kind).expect("a secret object"),
            self.enrolled_at(),
        )
        .await
        .expect("the secret is stored");
    }
}
