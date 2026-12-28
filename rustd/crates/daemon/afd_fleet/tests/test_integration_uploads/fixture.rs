//! Live Postgres + HTTPS bucket fixture shared by upload integration tests.
#![expect(
    clippy::expect_used,
    reason = "integration fixture fails loudly on unmet preconditions"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::durable_task::{
    DurableTaskDependencies, DurableTasks,
    storage::{CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore},
};
use afd_fleet::run::Runs;
use afd_fleet::upload::{StoreUploadInput, UploadConflictKind, Uploads};
use afd_turns::Turns;
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use serde_json::value::RawValue;

use crate::test_integration_durable_tasks::decisions::checkpoint_server::{HOST, Server};

pub(super) struct Fixture {
    database: TestDatabase,
    pub(super) db: afd_db::Db,
    pub(super) server: Option<Server>,
    pub(super) workspace_id: Uuid7,
    pub(super) fleet_id: Uuid7,
    pub(super) uploads: Uploads,
    pub(super) storage: Arc<R2CheckpointStore>,
    pub(super) tasks: DurableTasks,
}

impl Fixture {
    pub(super) async fn start() -> Self {
        let server = Server::start().await;
        Self::setup(server.client.clone(), Some(server)).await
    }

    pub(super) async fn setup(client: reqwest::Client, server: Option<Server>) -> Self {
        let database = TestDatabase::create().await;
        let (workspace_id, fleet_id) = seed_fleet(&database).await;
        let db = database.open(DbRole::Api, &[]).await;
        let kek = Arc::new(Kek::from_bytes([0x42; 32]));
        let storage = build_storage(&db, &kek, &workspace_id, client).await;
        let bus = afd_bus::test_util::unreachable();
        let uploads = Uploads::new(db.clone(), Some(Arc::clone(&storage)), Entropy::new())
            .with_bus(bus.clone());
        let tasks = DurableTasks::new(
            Runs::new(db.clone(), bus.clone(), Entropy::new()),
            Turns::new(db.clone(), bus, Entropy::new()),
            DurableTaskDependencies {
                admin_workspace: None,
                biller: Arc::new(afd_billing::ledger::LedgerBiller::new(db.clone())),
                providers: afd_credential::provider::Providers::new(
                    db.clone(),
                    kek,
                    Entropy::new(),
                ),
                github: None,
                storage: Some((*storage).clone()),
            },
        );
        Self {
            database,
            db,
            server,
            workspace_id,
            fleet_id,
            uploads,
            storage,
            tasks,
        }
    }

    pub(super) fn input(
        &self,
        op: &Uuid7,
        idx: usize,
        name: Option<&str>,
        bytes: Vec<u8>,
    ) -> StoreUploadInput {
        StoreUploadInput {
            workspace_id: self.workspace_id.clone(),
            fleet_id: self.fleet_id.clone(),
            operation_id: op.clone(),
            part_index: idx,
            conflict_kind: UploadConflictKind::Message,
            name: name.map(str::to_owned),
            declared_media_type: Some("application/octet-stream".to_owned()),
            bytes,
        }
    }

    pub(super) fn dead_uploads(&self) -> Uploads {
        Uploads::new(
            afd_db::test_util::unreachable_db(),
            Some(Arc::clone(&self.storage)),
            Entropy::new(),
        )
    }

    pub(super) fn object_count(&self) -> usize {
        self.server
            .as_ref()
            .expect("server")
            .objects
            .lock()
            .expect("objects")
            .len()
    }

    pub(super) async fn delete_fleet(&self) {
        let mut conn = self.db.acquire().await.expect("conn");
        sqlx::query("DELETE FROM fleet.fleets WHERE id = $1")
            .bind(&self.fleet_id)
            .execute(&mut *conn)
            .await
            .expect("delete fleet");
    }

    pub(super) async fn owner_with_stats(&self) -> afd_db::Db {
        let owner = self.database.open(DbRole::Migrator, &[]).await;
        afd_db::test_util::statements::install(&owner).await;
        owner
    }

    pub(super) async fn finish(self) {
        if let Some(server) = self.server {
            server.finish().await;
        }
        self.db.close().await;
        self.database.cleanup().await;
    }
}

async fn seed_fleet(database: &TestDatabase) -> (Uuid7, Uuid7) {
    let owner = database.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new().run(&owner).await.expect("migrate");
    let (tenant, workspace_id, fleet_id) = (mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace_id, &tenant)
        .insert(&mut *conn)
        .await
        .expect("ws");
    FleetSeed::new(&fleet_id, &workspace_id, &tenant, "active")
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);
    owner.close().await;
    (workspace_id, fleet_id)
}

async fn build_storage(
    db: &afd_db::Db,
    kek: &Arc<Kek>,
    workspace_id: &Uuid7,
    client: reqwest::Client,
) -> Arc<R2CheckpointStore> {
    let vault = Vault::new(db.clone(), Arc::clone(kek), Entropy::new());
    let bag = RawValue::from_string(
        serde_json::json!({"access_key_id":"test-key","secret_access_key":"test-secret"})
            .to_string(),
    )
    .expect("raw secret");
    vault
        .create(
            workspace_id,
            &SecretName::parse("upload-test-r2").expect("name"),
            &SecretBody::parse(&bag, Kind::PlatformKey).expect("body"),
            af_core::clock::now(),
        )
        .await
        .expect("store r2 cred");
    let keys = CheckpointKeys::new(
        db.clone(),
        vault,
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let config = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: format!("https://{HOST}"),
        bucket: "checkpoint-test".to_owned(),
        credential_name: "upload-test-r2".to_owned(),
    })
    .validate()
    .expect("valid config");
    let storage = Arc::new(R2CheckpointStore::new(
        config,
        workspace_id.clone(),
        keys,
        client,
    ));
    storage
        .verify_bucket()
        .await
        .expect("verify fixture bucket");
    storage
}

pub(super) fn pdf_bytes(size: usize) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n".to_vec();
    data.resize(size, b'x');
    data
}
