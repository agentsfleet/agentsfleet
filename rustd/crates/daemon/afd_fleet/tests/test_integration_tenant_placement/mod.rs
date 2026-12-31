//! Against a live datastore: a tenant's runner takes only its
//! tenant's work, never work that carries the platform model key, and the assignment
//! and the issue each refuse on their own.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::runner::{NetworkPolicy, SandboxTier};
use afd_db::test_util::mint_id;
use afd_fleet::run::{Acquired, Billed, Runs};

use crate::requests::{enrolment_tagged, placement_tag};
use crate::seed::{ACTOR, PROVIDER, REQUEST_JSON, reports_capable, select_fleet};
use crate::support::Fixtures;

/// A tenant's own model name, used when seeding a `model.tenant_models` row.
const TENANT_MODEL: &str = "tenant-own-model";

/// Which model posture a seeded fleet uses.
#[derive(Clone, Copy)]
enum FleetModel {
    Platform,
    Tenant,
}

/// One tenant's workspace and the tag its fleets and runners share.
struct Owner {
    tenant: Uuid7,
    workspace: Uuid7,
    tag: String,
}

impl Owner {
    /// A tenant whose first fleet creates it; `tag` keeps this test's fleets apart.
    fn new() -> Self {
        Self {
            tenant: mint_id(),
            workspace: mint_id(),
            tag: placement_tag(&mint_id()),
        }
    }

    /// A fleet on `model` with one queued turn.
    async fn fleet(&self, fixtures: &Fixtures, model: FleetModel) -> Uuid7 {
        let fleet = mint_id();
        fixtures
            .seed_fleet_on(&fleet, &self.workspace, &self.tenant, &self.tag, None)
            .await;
        if matches!(model, FleetModel::Tenant) {
            let model_id = mint_id();
            let mut connection = fixtures.database.acquire().await.expect("a connection");
            sqlx::query(
                "INSERT INTO model.tenant_models (id, tenant_id, workspace_id, model_name, secret_id, selected, created_at, updated_at) \
                 VALUES ($1, $2, NULL, $3, NULL, false, now(), now())",
            )
            .bind(&model_id)
            .bind(&self.tenant)
            .bind(TENANT_MODEL)
            .execute(&mut *connection)
            .await
            .expect("the tenant model row inserts");
            drop(connection);
            fixtures.set_model(&fleet, Some(&model_id)).await;
        }
        crate::queue::enqueue(
            &fixtures.database,
            &fleet,
            &self.workspace,
            ACTOR,
            "chat",
            REQUEST_JSON,
            fixtures.enrolled_at(),
        )
        .await;
        fleet
    }
}

/// A runner `tenant` registered, carrying `tag`, that has reported capable.
async fn tenant_runner(fixtures: &Fixtures, tenant: &Uuid7, tag: &str) -> Uuid7 {
    let request = enrolment_tagged(
        SandboxTier::Firecracker,
        NetworkPolicy::AllowListEgress,
        2,
        tag,
    );
    let registered = fixtures
        .runners()
        .register_tenant(
            tenant,
            &request,
            "fixture:tenant-owner",
            fixtures.enrolled_at(),
        )
        .await
        .expect("the tenant registers its runner");
    let runner = registered.runner_id;
    reports_capable(fixtures, &runner).await;
    runner
}

/// A platform runner carrying `tag`, that has reported capable.
async fn platform_runner(fixtures: &Fixtures, tag: &str) -> Uuid7 {
    let request = enrolment_tagged(
        SandboxTier::Firecracker,
        NetworkPolicy::AllowListEgress,
        2,
        tag,
    );
    let enrolled = fixtures
        .runners()
        .register(
            &request,
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("the platform registers its runner");
    reports_capable(fixtures, &enrolled.runner_id).await;
    enrolled.runner_id
}

/// Issues `held` to `runner`, billed to `tenant` under `posture`.
async fn issue(
    fixtures: &Fixtures,
    runs: &Runs,
    runner: &Uuid7,
    held: &Acquired,
    tenant: &Uuid7,
    posture: &str,
) -> bool {
    runs.issue(
        runner,
        held,
        Billed {
            tenant_id: tenant,
            posture,
            provider: PROVIDER,
            model: TENANT_MODEL,
        },
        fixtures.enrolled_at(),
    )
    .await
    .expect("the issue answers")
    .is_ok()
}

async fn scalar(fixtures: &Fixtures, statement: &'static str, id: &Uuid7) -> i64 {
    sqlx::query_scalar(statement)
        .bind(id)
        .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the count reads")
}

/// Runs ever issued to `runner`.
async fn runs_of(fixtures: &Fixtures, runner: &Uuid7) -> i64 {
    scalar(
        fixtures,
        "SELECT count(*) FROM loops.runs WHERE runner_id = $1",
        runner,
    )
    .await
}

/// Whether an assignment took `fleet`'s thread: creation writes it at fence 0, and
/// only a winning assignment raises the fence.
async fn thread_taken(fixtures: &Fixtures, fleet: &Uuid7) -> bool {
    scalar(
        fixtures,
        "SELECT count(*) FROM loops.threads WHERE fleet_id = $1 AND fencing_token > 0",
        fleet,
    )
    .await
        > 0
}

/// `fleet`'s thread as an assignment leaves it: its fence, deadline and holder.
async fn thread(fixtures: &Fixtures, fleet: &Uuid7) -> (i64, String, Option<Uuid7>) {
    sqlx::query_as(
        "SELECT fencing_token, run_expires_at::text, last_runner_id FROM loops.threads WHERE fleet_id = $1",
    )
    .bind(fleet)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the thread reads")
}

/// Lapses `fleet`'s assignment, as an expired run leaves it.
async fn lapse(fixtures: &Fixtures, fleet: &Uuid7) {
    sqlx::query(
        "UPDATE loops.threads SET run_expires_at = now() - interval '1 hour' WHERE fleet_id = $1",
    )
    .bind(fleet)
    .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the assignment lapses");
}

/// The assignment statement alone, bound as the ledger binds it; whether it assigned.
async fn assign_head(fixtures: &Fixtures, fleet: &Uuid7, runner: &Uuid7) -> bool {
    use afd_fleet::run::sql;
    use sqlx::Connection as _;
    let mut connection = fixtures.database.acquire().await.expect("a connection");
    let mut transaction = connection.begin().await.expect("an assignment transaction");
    let assigned = sqlx::query(sql::queue::ASSIGN_HEAD)
        .bind(fleet)
        .bind(runner)
        .bind(afd_runner::timing::RUN_TTL)
        .bind(afd_runner::timing::RUNNER_OFFLINE_AFTER)
        .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .bind(afd_state::sql::RUN_STATUS_EXPIRED)
        .bind(af_wire::durable_task::CAPABILITY)
        .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
        .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
        .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
        .bind(af_core::turn::status::RECEIVED)
        .bind(true)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .bind(None::<&Uuid7>)
        .bind(afd_billing::nanos::MS_PER_SEC)
        .bind(afd_billing::RUN_NANOS_PER_SEC)
        .bind(af_wire::usage::LineKind::Runtime.as_str())
        .bind(i64::from(u32::MAX))
        .bind(mint_id())
        .bind(None::<&Uuid7>)
        .bind(af_core::lane::lane_type::CHAT)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::RUNNING)
        .bind(afd_turns::Producer::SlackMention.as_str())
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(None::<i64>)
        .bind(af_core::lane::status::ASSIGNING)
        .fetch_optional(&mut *transaction)
        .await
        .expect("the assignment answers")
        .is_some();
    // As the ledger does: an assignment that took no head rolls its thread write back.
    if assigned {
        transaction.commit().await.expect("the assignment commits");
    } else {
        transaction
            .rollback()
            .await
            .expect("the refused assignment rolls back");
    }
    assigned
}

const SELF_MANAGED: &str = afd_billing::sql::posture::SELF_MANAGED;
const PLATFORM: &str = afd_billing::sql::posture::PLATFORM;

mod ownership;
mod platform_model;
mod waiting;
