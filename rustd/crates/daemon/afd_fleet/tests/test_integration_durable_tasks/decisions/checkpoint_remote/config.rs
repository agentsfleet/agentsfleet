//! Private synthetic credentials use the same encrypted vault and SDK configuration.

use super::super::{
    checkpoint::valid,
    checkpoint_server::{HOST, Server},
    fixture::Decisions,
};
use af_core::clock;
use afd_fleet::durable_task::{
    DurableTasks,
    storage::{CheckpointStorageConfig, R2CheckpointStore},
};
use afd_vault::{Kind, SecretBody, SecretName};
use serde_json::value::RawValue;

pub(super) const ACCESS_KEY: &str = "synthetic-checkpoint-key";
pub(super) const SECRET_KEY: &str = "synthetic-checkpoint-secret";

pub(crate) async fn configured(fixture: &Decisions<'_>, server: &Server) -> DurableTasks {
    configured_at(fixture, server, HOST).await
}

/// [`configured`], applying explicit [`afd_fleet::run::RunLimits`].
pub(crate) async fn configured_with_limits(
    fixture: &Decisions<'_>,
    server: &Server,
    limits: &afd_fleet::run::RunLimits,
) -> DurableTasks {
    let tasks = configured_at(fixture, server, HOST).await;
    let mut dependencies = fixture.dependencies.clone();
    dependencies.storage = Some(store_at(fixture, server, HOST));
    drop(tasks);
    DurableTasks::new(
        fixture.case.held.runs.clone().with_limits(*limits),
        fixture.case.turns.clone(),
        dependencies,
    )
}

/// [`configured`], with the storage endpoint at `host`.
pub(crate) async fn configured_at(
    fixture: &Decisions<'_>,
    server: &Server,
    host: &str,
) -> DurableTasks {
    let case = fixture.case;
    let secret = RawValue::from_string(
        serde_json::json!({"access_key_id": ACCESS_KEY, "secret_access_key": SECRET_KEY})
            .to_string(),
    )
    .expect("credentials JSON");
    fixture
        .vault
        .create(
            &case.scope.workspace_id,
            &SecretName::parse("checkpoint-test").expect("name"),
            &SecretBody::parse(&secret, Kind::PlatformKey).expect("credentials"),
            clock::now(),
        )
        .await
        .expect("encrypted storage secret");
    let mut dependencies = fixture.dependencies.clone();
    dependencies.storage = Some(store_at(fixture, server, host));
    DurableTasks::new(case.held.runs.clone(), case.turns.clone(), dependencies)
}

/// The storage [`configured_at`] wires, reading the credential it stored.
pub(crate) fn store_at(fixture: &Decisions<'_>, server: &Server, host: &str) -> R2CheckpointStore {
    R2CheckpointStore::new(
        valid(CheckpointStorageConfig {
            endpoint: format!("https://{host}"),
            bucket: "checkpoint-test".into(),
            credential_name: "checkpoint-test".into(),
        }),
        fixture.case.scope.workspace_id.clone(),
        fixture.keys(),
        server.client.clone(),
    )
}
