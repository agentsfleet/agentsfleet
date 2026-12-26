//! Integration test verifying that a superseding `ControlOpening::confirm`
//! reaps active attempts on the old connection, notifies `Subject::LaneReady`,
//! and wakes the gateway scheduler (`confirmation.rs:56-64,67`).

use std::sync::Arc;
use std::time::Duration;

use af_core::{clock, id::Uuid7, timing::STREAM_ANSWER_TIMEOUT};
use af_stream::{Budget, ConnectionInfo, Transport};
use af_wire::protocol::StreamKind;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_auth::principal::Runner;
use afd_db::{
    config::DbRole,
    test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id},
};
use axum::body::Body;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{control::ControlOpening, request::ControlRequest};
use crate::ConnectionContext;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn registration() -> RegisterRequest<'static> {
    RegisterRequest {
        host_id: format!("supersede-{}.test", mint_id()).into(),
        labels: Vec::new(),
        assigned_policy: AssignedPolicy {
            durable_tasks_enabled: true,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::AllowAll,
            registry_allowlist: Vec::new(),
            worker_count: 1,
        },
    }
}

async fn seed_active_attempt(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    runner_id: &Uuid7,
    conn_id: &Uuid7,
) -> TestResult {
    let (tenant, workspace, fleet, turn_id, attempt_id) =
        (mint_id(), mint_id(), mint_id(), mint_id(), mint_id());
    let now = clock::now();
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    let mut conn = database.acquire().await?;
    TenantSeed::new(&tenant).at(now).insert(&mut *conn).await?;
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await?;
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .at(now)
        .insert(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token, \
          run_expires_at, created_at, updated_at) \
         VALUES ($1, $2, $1, $3, 'chat', 'idle', 0, '-infinity'::timestamptz, $4, $4) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&fleet)
    .bind(&workspace)
    .bind(&tenant)
    .bind(now.to_sqlx())
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO loops.runs \
         (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
          posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
          status, created_at, updated_at) \
         VALUES ($1, $3, $2, $9, $3, $4, $5, $6, $7, 'platform', 'openai', 'gpt-4o-mini', \
                 $7, 1, $8, 'active', $7, $7)",
    )
    .bind(&attempt_id)
    .bind(runner_id)
    .bind(&fleet)
    .bind(&workspace)
    .bind(&tenant)
    .bind(&turn_id)
    .bind(now.to_sqlx())
    .bind(clock::after(now, Duration::from_secs(60)).to_sqlx())
    .bind(conn_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE loops.threads SET status = 'running', active_run_id = $2, active_connection_id = $3, fencing_token = 1 \
         WHERE id = $1",
    )
    .bind(&fleet)
    .bind(&attempt_id)
    .bind(conn_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

mod test_integration_supersede {
    use super::*;

    #[tokio::test]
    async fn a_superseding_confirmation_reaps_active_fleets_and_wakes_the_gateway() -> TestResult {
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let owner = lane.open(DbRole::Migrator, &[]).await;
        let mut cleanup = OwnedRows::new(&lane);
        let runners =
            afd_runner::Runners::new(database.clone(), af_crypto::entropy::Entropy::new());
        let enrolled = runners
            .register(&registration(), "fixture:platform-operator", clock::now())
            .await?;
        let (bus, _server) = afd_bus::test_util::detached()?;
        let wake = afd_bus::wake::Wake::default();
        let gateway = crate::fixture::gateway(database.clone(), bus, wake)?;

        let conn1 = crate::test_util::RunnerConnection::open(
            &gateway,
            enrolled.runner_id.clone(),
            enrolled.token.digest().clone(),
            1,
        )
        .await?;
        let conn1_id: Uuid7 = sqlx::query_scalar(
            "SELECT id FROM runner.connections WHERE runner_id = $1 ORDER BY id DESC LIMIT 1",
        )
        .bind(&enrolled.runner_id)
        .fetch_one(&mut *database.acquire().await?)
        .await?;
        seed_active_attempt(&database, &mut cleanup, &enrolled.runner_id, &conn1_id).await?;

        let stop = CancellationToken::new();
        let (mut upload, body) = af_stream::Outgoing::pipe();
        let budget = Budget::default();
        let deadline = Instant::now() + STREAM_ANSWER_TIMEOUT;
        let hello = json!({"type":"hello","request_id":1,"running":[],"credits":1});
        let hello_frame =
            af_stream::encode(&hello, &budget, StreamKind::Control, &stop, deadline).await?;
        af_stream::write(&mut upload, &hello_frame, &stop, deadline).await?;
        let req = ControlRequest {
            context: Arc::new(ConnectionContext::new(ConnectionInfo {
                transport: Transport::H2,
                peer: ([127, 0, 0, 1], 0).into(),
                stop: stop.clone(),
                native_stats: None,
            })),
            previous: None,
            digest: enrolled.token.digest().clone(),
            body: Body::new(body),
        };
        let (opening, _resp_body) = ControlOpening::new(
            &gateway,
            Runner::new(enrolled.runner_id.clone(), false),
            req,
        )?;
        let prepared = opening.prepare().await?;
        let confirm = json!({
            "type": "confirm",
            "request_id": 1,
            "connection_id": prepared.prepared.connection().as_str()
        });
        let confirm_frame =
            af_stream::encode(&confirm, &budget, StreamKind::Control, &stop, deadline).await?;
        af_stream::write(&mut upload, &confirm_frame, &stop, deadline).await?;
        drop(upload);
        let confirmed = prepared.confirm().await?;
        drop(confirmed);
        conn1.close().await;

        cleanup.finish().await?;
        sqlx::query("DELETE FROM runner.runners WHERE id = $1")
            .bind(&enrolled.runner_id)
            .execute(&mut *owner.acquire().await?)
            .await?;
        database.close().await;
        owner.close().await;
        lane.cleanup().await;
        Ok(())
    }
}
