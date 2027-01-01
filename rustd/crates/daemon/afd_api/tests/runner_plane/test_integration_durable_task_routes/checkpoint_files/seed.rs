//! Live Postgres + local TLS R2 fixture seeding a committed checkpoint over
//! both tenant and runner HTTP planes.

use af_wire::durable_task::CheckpointObject;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::{UserSeed, mint_id};
use afd_fleet::durable_task::DurableTaskRun;
use axum::Router;

use super::super::{
    binding::{Bound, bind},
    fixture::Fixture,
};
use super::r2::LocalR2;
use super::upload::{commit_page, plan_sample, upload_all};
use crate::harness;

pub(super) struct LiveCheckpointHttp {
    pub(super) fixture: Fixture,
    pub(super) r2: LocalR2,
    pub(super) bound: Bound,
    pub(super) tenant_router: Router,
    pub(super) tenant_token: String,
    pub(super) checkpoint_id: String,
    pub(super) report_chunk_one_id: String,
    pub(super) report_chunk_two_id: String,
    pub(super) history_id: String,
}

impl LiveCheckpointHttp {
    pub(super) async fn create() -> Self {
        let r2 = LocalR2::start().await;
        let fixture = Fixture::with_storage_client(r2.client.clone()).await;
        let bound = bind(&fixture).await;
        let (tenant_token, tenant_router) = build_tenant_router(&fixture).await;
        Self {
            fixture,
            r2,
            bound,
            tenant_router,
            tenant_token,
            checkpoint_id: String::new(),
            report_chunk_one_id: String::new(),
            report_chunk_two_id: String::new(),
            history_id: String::new(),
        }
    }

    pub(super) fn runner_router(&self) -> &Router {
        &self.fixture.router
    }

    pub(super) fn tenant_files(&self, suffix: &str) -> String {
        format!(
            "/v1/workspaces/{}/fleets/{}/durable_tasks/{}/files{suffix}",
            self.fixture.owner.workspace, self.fixture.owner.fleet, self.bound.task
        )
    }

    pub(super) fn runner_files(&self, suffix: &str) -> String {
        format!(
            "/v1/runners/me/runs/{}/durable_tasks/{}/files{suffix}",
            self.fixture.run.id, self.bound.task
        )
    }

    pub(super) async fn commit_sample_checkpoint(&mut self) {
        let run = DurableTaskRun {
            runner_id: &self.fixture.runner.id,
            run_id: &self.fixture.run.id,
            fencing_token: self.fixture.run.fence,
        };
        let (bundle, c1, c2, history) = (
            b"nested-packed-data",
            b"hello-",
            b"world-2026",
            b"secret-chat-history",
        );
        let plan = plan_sample(
            &self.fixture.tasks,
            run,
            &self.bound,
            bundle,
            c1,
            c2,
            history,
        )
        .await;
        let items: [(&str, &[u8]); 4] = [
            ("file", bundle),
            ("file", c1),
            ("file", c2),
            ("history", history),
        ];
        let [b_obj, o1, o2, h_obj]: [CheckpointObject; 4] = upload_all(
            &self.fixture.tasks,
            run,
            &self.fixture.owner.workspace,
            &self.bound,
            &plan,
            &self.r2,
            &items,
        )
        .await
        .try_into()
        .expect("four sample objects");
        self.checkpoint_id.clone_from(&plan.checkpoint_id);
        self.report_chunk_one_id.clone_from(&o1.object_id);
        self.report_chunk_two_id.clone_from(&o2.object_id);
        self.history_id.clone_from(&h_obj.object_id);
        commit_page(
            &self.fixture.tasks,
            run,
            &self.bound,
            &plan,
            &b_obj,
            &o1,
            &o2,
            &h_obj,
        )
        .await;
    }

    pub(super) async fn finish(self) {
        drop(self.tenant_router);
        self.fixture.finish().await;
        self.r2.finish().await;
    }
}

async fn build_tenant_router(fixture: &Fixture) -> (String, Router) {
    let subject = format!("user_ckpt_files_{}", mint_id());
    let tenant_token = format!("ak_{}", "beaf".repeat(16));
    let mut conn = fixture.database.acquire().await.expect("seed user conn");
    UserSeed::new(
        &mint_id(),
        &fixture.owner.tenant,
        &subject,
        "ckpt-files@example.test",
    )
    .insert(&mut *conn)
    .await
    .expect("seed tenant user");
    drop(conn);
    let tenant_router = harness::Fleet::live(
        fixture.database.clone(),
        &subject,
        ScopeSet::from_scopes(&[Scope::FleetRead]),
    )
    .with_live_api_key(&tenant_token, &subject)
    .with_owned_workspace(fixture.owner.workspace.clone())
    .with_durable_tasks(fixture.tasks.clone())
    .router();
    (tenant_token, tenant_router)
}
