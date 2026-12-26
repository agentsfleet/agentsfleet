//! The credential store against live Postgres: the shared [`Fixture`] every
//! case seeds through, and one module per concern.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::envelope::{Envelope, Sealer};
use af_crypto::secret::Kek;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    DefaultSeed, ModelSeed, PlatformDefault, TenantSeed, TestDatabase, WorkspaceSeed, mint_id,
};
use afd_vault::Vault;
use jiff::Timestamp;

mod activation;
mod activation_ceiling;
mod decision_keys;
mod provider_resolution;
mod registry;
mod registry_default;
mod registry_page;
mod registry_tenancy;
mod registry_walk;
mod resolution_locks;
mod rotation;
mod selection_pointer;
mod workspace_credentials;

const NOW: Timestamp = Timestamp::constant(1_760_000_000, 0);
const KEY_NAME: &str = "provider-handle";

/// The tests here that seed a platform default, one at a time.
///
/// The platform read takes the newest active default in the deployment
/// (ISO-3 in `docs/architecture/testing.md`), so two of these tests seeding
/// at once each read the other's row and fail to open its key.
static DEFAULT_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A seeded platform default, held with this binary's serial lock. Fields
/// drop in order: the row goes before the next test may seed its own.
struct HeldDefault {
    _default: PlatformDefault,
    _serial: tokio::sync::MutexGuard<'static, ()>,
}

/// Selects one of a tenant's entries and clears the rest, as a raw write.
///
/// `$1` tenant · `$2` entry.
const POINT_SELECTION: &str = "\
UPDATE model.tenant_models SET selected = (id = $2), updated_at = now()
 WHERE tenant_id = $1";

struct Fixture {
    lane: TestDatabase,
    database: Db,
    vault: Vault,
    kek: Arc<Kek>,
    tenant: Uuid7,
    workspace: Uuid7,
}

impl Fixture {
    const fn key<'fixture>(
        &'fixture self,
        name: &'fixture str,
    ) -> afd_credential::provider::KeyRef<'fixture> {
        afd_credential::provider::KeyRef {
            workspace_id: &self.workspace,
            name,
        }
    }

    async fn create() -> Self {
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let kek = Arc::new(Kek::from_bytes([0x42; 32]));
        let fixture = Self {
            vault: Vault::new(
                database.clone(),
                Arc::clone(&kek),
                af_crypto::entropy::Entropy::new(),
            ),
            database,
            tenant: id(),
            workspace: id(),
            kek,
            lane,
        };
        fixture.seed_scope().await;
        fixture
    }

    /// A tenant row with NO workspace under it.
    ///
    /// Deliberately lacks any workspace that an explicit credential reference
    /// could name, so activation must refuse without reading another account.
    /// Seeded as its own tenant rather than by deleting this fixture's
    /// workspace, which the vault rows reference.
    async fn seed_tenant_without_workspace(&self) -> Uuid7 {
        let orphan = id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&orphan)
            .name("No workspace")
            .insert(&mut *connection)
            .await
            .expect("the workspace-less tenant seeds");
        orphan
    }

    async fn seed_scope(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Credential rotation")
            .insert(&mut *connection)
            .await
            .expect("the vault scope's tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .insert(&mut *connection)
            .await
            .expect("the vault scope seeds");
    }

    async fn seed(&self, name: &str, plaintext: &[u8]) {
        self.seed_at(&self.workspace, name, plaintext).await;
    }

    async fn seed_tenant(&self, name: &str, plaintext: &[u8]) {
        let envelope = Sealer::new()
            .seal(
                &self.kek,
                &Aad::tenant_secret_current(self.tenant.as_str(), name),
                plaintext,
            )
            .expect("the tenant fixture envelope seals");
        self.insert_tenant(name, &envelope).await;
    }

    async fn insert_tenant(&self, name: &str, envelope: &Envelope) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "INSERT INTO vault.tenant_secrets \
               (id, tenant_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
                secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'connection', now(), now()) \
             ON CONFLICT (tenant_id, key_name) DO UPDATE SET \
               dek_ciphertext = EXCLUDED.dek_ciphertext, \
               dek_nonce = EXCLUDED.dek_nonce, \
               dek_tag = EXCLUDED.dek_tag, \
               secret_nonce = EXCLUDED.secret_nonce, \
               secret_ciphertext = EXCLUDED.secret_ciphertext, \
               secret_tag = EXCLUDED.secret_tag, \
               kek_version = EXCLUDED.kek_version, \
               updated_at = now()",
        )
        .bind(mint_id())
        .bind(&self.tenant)
        .bind(name)
        .bind(envelope.wrapped_dek())
        .bind(envelope.dek_nonce().as_slice())
        .bind(envelope.dek_tag().as_slice())
        .bind(envelope.payload_nonce().as_slice())
        .bind(envelope.payload_ciphertext())
        .bind(envelope.payload_tag().as_slice())
        .bind(envelope.kek_version())
        .execute(&mut *connection)
        .await
        .expect("the tenant vault fixture row inserts");
    }

    async fn seed_at(&self, workspace: &Uuid7, name: &str, plaintext: &[u8]) {
        let envelope = Sealer::new()
            .seal(&self.kek, &Aad::new(workspace.as_str(), name), plaintext)
            .expect("the fixture envelope seals");
        self.insert_at(workspace, name, &envelope).await;
    }

    /// Seeds a credential WITH the non-secret projection columns.
    ///
    /// `seed` leaves `meta_provider` and `meta_has_key` NULL, which is what a
    /// row storing something other than a provider credential looks like. The
    /// activation gate reads exactly those two, so a test about the gate has to
    /// be able to set them.
    async fn seed_with_shape(
        &self,
        name: &str,
        plaintext: &[u8],
        meta_provider: Option<&str>,
        meta_has_key: Option<bool>,
    ) {
        self.seed_in_workspace(
            &self.workspace,
            name,
            plaintext,
            meta_provider,
            meta_has_key,
        )
        .await;
    }

    async fn seed_in_workspace(
        &self,
        workspace: &Uuid7,
        name: &str,
        plaintext: &[u8],
        meta_provider: Option<&str>,
        meta_has_key: Option<bool>,
    ) {
        self.seed_at(workspace, name, plaintext).await;
        let meta_kind = match meta_provider {
            Some("openai-compatible") => "custom_endpoint",
            Some(_) => "provider_key",
            None => "custom_secret",
        };
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "UPDATE vault.secrets SET meta_kind = $3, meta_provider = $4, meta_has_key = $5 \
             WHERE workspace_id = $1 AND key_name = $2",
        )
        .bind(workspace)
        .bind(name)
        .bind(meta_kind)
        .bind(meta_provider)
        .bind(meta_has_key)
        .execute(&mut *connection)
        .await
        .expect("the projection columns seed");
    }

    /// Publishes synthetic identity evidence and a zero-priced test quote.
    async fn seed_catalogue(&self, provider: &str, model: &str, cap: i32) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        ModelSeed::new(&mint_id(), provider, model, cap)
            .verified_at(NOW)
            .insert(&mut *connection)
            .await
            .expect("the catalogue row seeds");
    }

    /// Publishes one ACTIVE platform default, for the reset's copy path, and
    /// holds it.
    ///
    /// `model.platform_defaults` has no tenant column and the read is
    /// `WHERE active = true ... LIMIT 1`, so a caller seeding one is naming the
    /// deployment's default and not its own — see `registry.rs`'s header on
    /// what that costs and which half is therefore graded. Pass a provider name
    /// no other test uses: the key is the provider.
    ///
    /// Drop the hold before cleanup — the row points at this fixture's
    /// workspace, and the scope teardown cannot delete a workspace something
    /// still references. A test that panics first drops it while unwinding, so
    /// the row never outlives the test either way.
    async fn seed_platform_default(&self, provider: &str, model: &str, cap: i32) -> HeldDefault {
        // Taken before the row exists, and released after it is gone.
        let serial = DEFAULT_SERIAL.lock().await;
        let default = PlatformDefault::hold(
            &self.database,
            DefaultSeed {
                provider,
                source_workspace_id: &self.workspace,
                model,
                context_cap_tokens: cap,
                created_at: NOW,
            },
        )
        .await;
        HeldDefault {
            _default: default,
            _serial: serial,
        }
    }

    /// Selects one of `tenant`'s registry entries straight on its row.
    ///
    /// Written as the row rather than through `activate`, so a test about the
    /// page or the selection does not also depend on the catalogue gate and a
    /// decrypt. Only the tenant's own rows are written.
    async fn point_selection_at(&self, tenant: &Uuid7, entry: &Uuid7) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(POINT_SELECTION)
            .bind(tenant)
            .bind(entry)
            .execute(&mut *connection)
            .await
            .expect("the selection points at the entry");
    }

    async fn insert_at(&self, workspace: &Uuid7, name: &str, envelope: &Envelope) {
        let meta_kind = if name.starts_with("app-") || name.starts_with("decision-") {
            "platform_key"
        } else {
            "connection"
        };
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "INSERT INTO vault.secrets \
               (id, workspace_id, key_name, kek_version, dek_ciphertext, dek_nonce, dek_tag, \
                secret_nonce, secret_ciphertext, secret_tag, meta_kind, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now())",
        )
        .bind(mint_id())
        .bind(workspace)
        .bind(name)
        .bind(envelope.kek_version())
        .bind(envelope.wrapped_dek())
        .bind(envelope.dek_nonce().as_slice())
        .bind(envelope.dek_tag().as_slice())
        .bind(envelope.payload_nonce().as_slice())
        .bind(envelope.payload_ciphertext())
        .bind(envelope.payload_tag().as_slice())
        .bind(meta_kind)
        .execute(&mut *connection)
        .await
        .expect("the sealed handle seeds");
    }

    async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped fixture cleans up");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}

fn id() -> Uuid7 {
    mint_id()
}
