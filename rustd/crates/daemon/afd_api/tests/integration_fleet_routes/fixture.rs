//! Each case owns its account, a member of it, and a configured model.

use super::{bucket, json_body, mint, seed, send};
use crate::harness::Fleet;
use af_core::id::Uuid7;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::{
    Db,
    config::DbRole,
    test_util::{OwnedRows, TestDatabase},
};
use afd_fleet::durable_task::storage::{
    CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore,
};
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use axum::Router;
use http::{Method, StatusCode, header};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower::ServiceExt as _;

/// A browser session's bearer; the harness verifier accepts any unmarked one.
pub(super) const SESSION: &str = "fixture.header.payload";

/// The first message every created fleet is sent.
pub(super) const FIRST_MESSAGE: &str = "Investigate checkout";

pub(super) struct Fixture {
    pub(super) db: Db,
    pub(super) owner: Uuid7,
    pub(super) tenant: Uuid7,
    pub(super) workspace: Uuid7,
    pub(super) model: Uuid7,
    pub(super) catalogue: Uuid7,
    /// The owner's API key: a machine acting for the account.
    pub(super) token: String,
    /// A second person, a member of the owner's account.
    pub(super) member: Uuid7,
    member_tenant: Uuid7,
    cleanup: OwnedRows,
    lane: TestDatabase,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        Self::in_database(TestDatabase::shared()).await
    }

    pub(super) async fn in_database(lane: TestDatabase) -> Self {
        let mut f = Self {
            db: lane.open(DbRole::Api, &[]).await,
            cleanup: OwnedRows::new(&lane),
            lane,
            owner: mint(),
            tenant: mint(),
            workspace: mint(),
            model: mint(),
            catalogue: mint(),
            member: mint(),
            member_tenant: mint(),
            token: format!("ak_{}{}", mint(), mint()).replace('-', ""),
        };
        f.cleanup.record_text(
            "DELETE FROM loops.replay_receipts WHERE scope LIKE $1",
            &format!("{}:%", f.workspace),
        );
        f.cleanup.record(
            "DELETE FROM fleet.fleets WHERE workspace_id=$1",
            &f.workspace,
        );
        f.cleanup
            .record("DELETE FROM identity.tenants WHERE id=$1", &f.tenant);
        f.cleanup
            .record("DELETE FROM identity.tenants WHERE id=$1", &f.member_tenant);
        f.cleanup.record(
            "DELETE FROM model.platform_models WHERE id=$1",
            &f.catalogue,
        );
        seed::account(&f).await;
        seed::member(&f, &f.member_tenant).await;
        seed::model(&f).await;
        f
    }

    /// The router an API key of the owner's reaches, holding `scopes`.
    pub(super) fn services(&self, scopes: &[Scope]) -> Fleet {
        Fleet::live(
            self.db.clone(),
            self.owner.as_str(),
            ScopeSet::from_scopes(scopes),
        )
        .with_live_api_key(&self.token, self.owner.as_str())
        .at(af_core::clock::now())
        .with_owned_workspace(self.workspace.clone())
    }

    /// The router the owner's API key reaches, holding every scope.
    pub(super) fn router(&self) -> Router {
        self.services(&Scope::ALL).router()
    }

    pub(super) async fn router_with_uploads(
        &self,
    ) -> (Router, Arc<Mutex<BTreeMap<String, Vec<u8>>>>) {
        self.router_with_uploads_and_github(crate::harness::GithubState::Disconnected)
            .await
    }

    pub(super) async fn router_with_uploads_and_github(
        &self,
        github: crate::harness::GithubState,
    ) -> (Router, Arc<Mutex<BTreeMap<String, Vec<u8>>>>) {
        let (store, objects) = start_upload_bucket(&self.db, &self.workspace).await;
        (
            self.services(&Scope::ALL)
                .with_upload_storage(self.db.clone(), store)
                .with_github(github)
                .router(),
            objects,
        )
    }

    pub(super) async fn router_with_unreachable_uploads(&self) -> Router {
        let store = start_unreachable_upload_bucket(&self.db, &self.workspace).await;
        self.services(&Scope::ALL)
            .with_upload_storage(self.db.clone(), store)
            .router()
    }

    pub(super) async fn signed_in_with_uploads(&self, subject: &str) -> Router {
        let (store, _) = start_upload_bucket(&self.db, &self.workspace).await;
        let scopes = ScopeSet::from_scopes(&Scope::ALL);
        Fleet::live(self.db.clone(), subject, scopes)
            .at(af_core::clock::now())
            .with_owned_workspace(self.workspace.clone())
            .with_dashboard_holding(subject, scopes)
            .with_upload_storage(self.db.clone(), store)
            .router()
    }

    /// Sends a raw `multipart/form-data` request to `uri`.
    pub(super) async fn send_multipart(
        router: &Router,
        uri: &str,
        bearer: &str,
        boundary: &str,
        body: Vec<u8>,
    ) -> axum::response::Response {
        let req = http::Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(axum::body::Body::from(body))
            .expect("multipart request");
        router.clone().oneshot(req).await.expect("infallible")
    }

    /// The router `subject`'s browser session reaches, holding every scope:
    /// send [`SESSION`] as its bearer.
    pub(super) fn signed_in(&self, subject: &str) -> Router {
        let scopes = ScopeSet::from_scopes(&Scope::ALL);
        Fleet::live(self.db.clone(), subject, scopes)
            .at(af_core::clock::now())
            .with_owned_workspace(self.workspace.clone())
            .with_dashboard_holding(subject, scopes)
            .router()
    }

    pub(super) fn fleets(&self) -> String {
        format!("/v1/workspaces/{}/fleets", self.workspace)
    }

    pub(super) fn fleet(&self, fleet: &str) -> String {
        format!("{}/{fleet}", self.fleets())
    }

    /// Creates a fleet from its first message through `router` as `bearer`,
    /// answering the create's body.
    pub(super) async fn create_fleet(&self, router: &Router, bearer: &str) -> Value {
        let body = json!({
            "message": FIRST_MESSAGE,
            "operation_id": mint(),
            "model_ref": self.model,
        });
        let created = send(
            router,
            Method::POST,
            &self.fleets(),
            Some(bearer),
            &body.to_string(),
        )
        .await;
        assert_eq!(created.status(), StatusCode::CREATED);
        json_body(created).await
    }

    /// A second registered model whose chat completions carry no image, by
    /// its reference and the name it answers to.
    pub(super) async fn chat_model(&mut self) -> (Uuid7, String) {
        let (catalogue, entry) = (mint(), mint());
        seed::chat_model(self, &catalogue, &entry).await;
        self.cleanup
            .record("DELETE FROM model.platform_models WHERE id=$1", &catalogue);
        (entry, format!("workspace-model-{catalogue}"))
    }

    /// A second registered model that lists but routes nowhere, by its
    /// reference.
    pub(super) async fn unroutable_model(&mut self) -> Uuid7 {
        let (catalogue, entry) = (mint(), mint());
        seed::unroutable_model(self, &catalogue, &entry).await;
        self.cleanup
            .record("DELETE FROM model.platform_models WHERE id=$1", &catalogue);
        entry
    }

    pub(super) async fn cleanup(mut self) {
        self.cleanup.finish().await.expect("remove fixture rows");
        self.db.close().await;
        self.lane.cleanup().await;
    }
}

const BUCKET_HOST: &str = "00000000000000000000000000000000.r2.cloudflarestorage.com";

async fn spawn_bucket_server(
    pause: Option<Arc<bucket::PutPause>>,
) -> (reqwest::Client, Arc<Mutex<BTreeMap<String, Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (root, tls) = afd_fleet::test_util::tls::server(BUCKET_HOST);
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture pins CA to local listener"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .add_root_certificate(root)
        .resolve(BUCKET_HOST, addr)
        .build()
        .expect("client");
    let objects = Arc::new(Mutex::new(BTreeMap::new()));
    let store_map = Arc::clone(&objects);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let pause = pause.clone();
            let (tls, map) = (tls.clone(), Arc::clone(&store_map));
            tokio::spawn(async move {
                if let Ok(mut s) = tls.accept(tcp).await {
                    bucket::serve_bucket_conn(&mut s, &map, pause.as_deref()).await;
                }
            });
        }
    });
    (client, objects)
}

pub(super) async fn start_upload_bucket(
    db: &Db,
    workspace_id: &Uuid7,
) -> (
    Arc<R2CheckpointStore>,
    Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
) {
    upload_bucket_with_pause(db, workspace_id, None).await
}

pub(super) async fn upload_bucket_with_pause(
    db: &Db,
    workspace_id: &Uuid7,
    pause: Option<Arc<bucket::PutPause>>,
) -> (
    Arc<R2CheckpointStore>,
    Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
) {
    let (client, objects) = spawn_bucket_server(pause).await;
    let kek = Arc::new(af_crypto::secret::Kek::from_bytes([0x42; 32]));
    let vault = Vault::new(db.clone(), kek, af_crypto::entropy::Entropy::new());
    let raw = serde_json::value::RawValue::from_string(
        json!({"access_key_id":"k","secret_access_key":"s"}).to_string(),
    )
    .expect("raw");
    vault
        .create(
            workspace_id,
            &SecretName::parse("route-test-r2").expect("name"),
            &SecretBody::parse(&raw, Kind::PlatformKey).expect("body"),
            af_core::clock::now(),
        )
        .await
        .expect("cred");
    let keys = CheckpointKeys::new(
        db.clone(),
        vault,
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let cfg = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: format!("https://{BUCKET_HOST}"),
        bucket: "route-test".to_owned(),
        credential_name: "route-test-r2".to_owned(),
    })
    .validate()
    .expect("cfg");
    let storage = Arc::new(R2CheckpointStore::new(
        cfg,
        workspace_id.clone(),
        keys,
        client,
    ));
    storage.verify_bucket().await.expect("verify route bucket");
    (storage, objects)
}

pub(super) async fn start_unreachable_upload_bucket(
    db: &Db,
    workspace_id: &Uuid7,
) -> Arc<R2CheckpointStore> {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let closed_addr = listener.local_addr().expect("addr");
    drop(listener);
    #[expect(
        clippy::disallowed_methods,
        reason = "fixture pins dead localhost port for connection-refused error test"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(2))
        .resolve(BUCKET_HOST, closed_addr)
        .build()
        .expect("client");
    let kek = Arc::new(af_crypto::secret::Kek::from_bytes([0x43; 32]));
    let vault = Vault::new(db.clone(), kek, af_crypto::entropy::Entropy::new());
    let raw = serde_json::value::RawValue::from_string(
        json!({"access_key_id":"k","secret_access_key":"s"}).to_string(),
    )
    .expect("raw");
    vault
        .create(
            workspace_id,
            &SecretName::parse("route-test-r2-down").expect("name"),
            &SecretBody::parse(&raw, Kind::PlatformKey).expect("body"),
            af_core::clock::now(),
        )
        .await
        .expect("cred");
    let keys = CheckpointKeys::new(
        db.clone(),
        vault,
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let cfg = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: format!("https://{BUCKET_HOST}"),
        bucket: "route-test".to_owned(),
        credential_name: "route-test-r2-down".to_owned(),
    })
    .validate()
    .expect("cfg");
    Arc::new(R2CheckpointStore::new(
        cfg,
        workspace_id.clone(),
        keys,
        client,
    ))
}
