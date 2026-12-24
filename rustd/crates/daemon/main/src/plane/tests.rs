//! Composition-root ownership proofs.

#![expect(
    clippy::expect_used,
    reason = "test construction failures should stop the mapping proof"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "the plane is built only to compare store addresses; its clients never send a request"
)]

use std::sync::Arc;

use af_crypto::secret::Kek;
use af_observability::Analytics;
use afd_api_ingress::services::IngressPlane;
use afd_api_operator::OperatorPlane;
use afd_api_runner::services::RunnerPlane;
use afd_api_tenant::services::TenantPlane;
use afd_auth::{NoApiKeyVerifier, NoCapabilitySource, NoVerifier};
use afd_credential::credential::platform::Platform;
use afd_credential::credential::{Broker, Vendors};
use afd_credential::secrets::Registry;
use afd_http::services::Shared;
use afd_sse::{Live, StreamLimit};

use super::{
    ApiKeysBackend, Capabilities, LoginConfig, PlaneParts, ServingPlane, Sessions, SignupWriteback,
};

/// Where a person is sent, which the plane must never confuse with the API.
const DASHBOARD: &str = "https://app.fixture.test";

/// Where API calls and machine callbacks go.
const DEPLOYMENT: &str = "https://api.fixture.test";

fn same<T: ?Sized>(left: &T, right: &T) -> bool {
    std::ptr::eq(left, right)
}

pub(super) fn plane() -> ServingPlane {
    plane_with(None)
}

fn plane_with(admin: Option<af_core::id::Uuid7>) -> ServingPlane {
    plane_storing(admin, None)
}

fn plane_storing(
    admin: Option<af_core::id::Uuid7>,
    checkpoint_storage: Option<
        garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>,
    >,
) -> ServingPlane {
    let database = afd_db::test_util::unreachable_db();
    let vendors = Vendors::new(Platform::empty(), reqwest::Client::new());
    ServingPlane::new(PlaneParts {
        runtime: crate::preflight::runtime::read(&af_core::env::MapEnv::default())
            .expect("default runtime settings"),
        storage_client: reqwest::Client::new(),
        database,
        bus: afd_bus::test_util::unreachable(),
        kek: Arc::new(Kek::from_bytes([0x2a; 32])),
        capabilities: Capabilities::Unconfigured(NoCapabilitySource),
        signup_writeback: SignupWriteback::Unconfigured(crate::identity::NoWriteback),
        sessions: Sessions::Unconfigured(NoVerifier),
        api_keys: ApiKeysBackend::Unconfigured(NoApiKeyVerifier),
        directory: crate::identity::Directory::Clerk(afd_state::Credentials::new(
            afd_db::test_util::unreachable_db(),
        )),
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::new(vendors),
        )),
        runner_wake: afd_bus::wake::Wake::default(),
        frame_memory: af_stream::MemoryLimits::default(),
        live: Live::detached(StreamLimit::new(4)),
        // No admin workspace by default: the fail-closed deployment state,
        // which is what this fixture is for — the plane must map every service
        // to its own store whether or not one is present.
        platform_admin_workspace: admin,
        checkpoint_storage,
        identity_webhook_secret: None,
        analytics: Analytics::silent(),
        slack_api_base: String::new(),
        vendor_client: reqwest::Client::new(),
        memory_client: reqwest::Client::new(),
        login: LoginConfig {
            cli_oauth: None,
            mcp: None,
            app_url: afd_connector::Dashboard::parse(DASHBOARD)
                .expect("the fixture dashboard is a URL"),
            api_url: DEPLOYMENT.into(),
        },
    })
}

#[tokio::test]
async fn production_plane_maps_every_service_to_its_owned_store() {
    let plane = plane();

    assert!(same(Shared::authenticator(&plane), &plane.authenticator));
    assert!(same(
        IngressPlane::signup_metadata(&plane),
        &plane.signup_writeback
    ));
    assert!(same(RunnerPlane::runners(&plane), &plane.runners));
    assert!(same(OperatorPlane::runners(&plane), &plane.runners));
    assert!(same(RunnerPlane::runs(&plane), &plane.runs));
    assert!(same(RunnerPlane::artifact_store(&plane), &plane.uploads));
    assert!(Arc::ptr_eq(&plane.biller(), &plane.runs.biller));
    let _capture = af_core::test_util::trace::Capture::install();
    let stop = tokio_util::sync::CancellationToken::new();
    let closed = tokio_util::sync::CancellationToken::new();
    let drain = crate::serve::Drain::new().with_runner_streams(
        plane.runner_streams().clone(),
        stop.clone(),
        closed,
    );
    let settled = drain.settle(std::time::Duration::from_millis(5)).await;
    assert!(!settled.completed && stop.is_cancelled());
    assert_eq!(
        TenantPlane::cli_oauth_config(&plane),
        plane.login.cli_oauth.as_ref()
    );
    assert!(same(Shared::workspaces(&plane), &plane.tenant.workspaces));
    assert!(same(
        TenantPlane::workspace_directory(&plane),
        &plane.tenant.workspaces
    ));
    assert!(same(TenantPlane::api_keys(&plane), &plane.api_keys));
    assert!(same(TenantPlane::fleets(&plane), &plane.tenant.fleets));
    assert!(same(RunnerPlane::fleets(&plane), &plane.tenant.fleets));
}

/// The tenant and runner planes drive native tasks through one owner, so a task
/// bound on one plane is the task the other reports against.
#[tokio::test]
async fn every_plane_drives_native_durable_tasks_through_the_one_durable_task_owner() {
    let plane = plane();

    assert!(std::ptr::addr_eq(
        TenantPlane::tasks(&plane),
        &raw const plane.tasks
    ));
    assert!(std::ptr::addr_eq(
        RunnerPlane::tasks(&plane),
        &raw const plane.tasks
    ));
    assert!(std::ptr::addr_eq(
        IngressPlane::tasks(&plane),
        &raw const plane.tasks
    ));
}

/// The second half of the service map: the stores the tenant, runner and
/// operator planes each reach for activity, money and administration.
#[tokio::test]
async fn production_plane_maps_every_activity_and_admin_service_to_its_owned_store() {
    let plane = plane();

    assert!(same(
        TenantPlane::onboarding(&plane),
        &plane.tenant.onboarding
    ));
    assert!(same(
        TenantPlane::approvals(&plane),
        &plane.activity.approvals
    ));
    assert!(same(
        IngressPlane::approvals(&plane),
        &plane.activity.approvals
    ));
    assert!(same(TenantPlane::access(&plane), &plane.activity.access));
    assert!(same(
        TenantPlane::repositories(&plane),
        &plane.activity.repositories
    ));
    assert!(same(TenantPlane::events(&plane), &plane.activity.events));
    assert!(same(RunnerPlane::events(&plane), &plane.activity.events));
    assert!(same(TenantPlane::live(&plane), &plane.live));
    assert!(same(TenantPlane::analytics(&plane), &plane.analytics));
    assert!(same(
        TenantPlane::steering(&plane),
        &plane.activity.steering
    ));
    assert!(same(
        RunnerPlane::steering(&plane),
        &plane.activity.steering
    ));
    assert!(same(TenantPlane::memories(&plane), &plane.runs.memories));
    assert!(same(TenantPlane::secrets(&plane), &plane.tenant.secrets));
    assert!(same(TenantPlane::billing(&plane), &plane.tenant.billing));
    assert!(same(TenantPlane::catalogue(&plane), &plane.tenant.models));
    assert!(same(
        OperatorPlane::runner_run_history(&plane),
        &plane.admin.runner_run_history
    ));
    assert!(same(OperatorPlane::models(&plane), &plane.admin.models));
    assert!(same(
        OperatorPlane::platform_keys(&plane),
        &plane.admin.platform_keys
    ));
    assert!(same(
        OperatorPlane::checkpoint_keys(&plane),
        plane.runs.turn_checkpoints.keys()
    ));
    assert_eq!(OperatorPlane::platform_admin_workspace(&plane), None);
    assert_eq!(TenantPlane::deployment(&plane), DEPLOYMENT);
    assert!(Shared::now(&plane) > jiff::Timestamp::UNIX_EPOCH);
}

/// The fleet, outbound and tenant surfaces each hand a route the store the
/// plane built for it, so no two routes share one by accident.
#[tokio::test]
async fn production_plane_maps_every_surface_to_its_owned_store() {
    let plane = plane();

    assert!(same(TenantPlane::creations(&plane), &plane.creations));
    assert!(same(TenantPlane::ingress(&plane), &plane.activity.ingress));
    assert!(same(IngressPlane::ingress(&plane), &plane.activity.ingress));
    assert!(same(
        TenantPlane::schedules(&plane),
        &plane.outbound.schedules
    ));
    assert!(same(
        RunnerPlane::schedules(&plane),
        &plane.outbound.schedules
    ));
    assert!(same(
        TenantPlane::connectors(&plane),
        &plane.outbound.connectors
    ));
    assert!(same(
        IngressPlane::connectors(&plane),
        &plane.outbound.connectors
    ));
    assert!(same(
        RunnerPlane::interjector(&plane),
        &plane.outbound.interjector
    ));
    assert!(same(
        TenantPlane::invite_mail(&plane),
        &plane.tenant.invite_mail
    ));
    assert!(same(IngressPlane::signups(&plane), &plane.tenant.signups));
    assert!(same(TenantPlane::team(&plane), &plane.tenant.team));
}

/// Each deployment fact reaches the route that needs it as it was booted: the
/// dashboard a person is sent to is not the API, and a deployment with no admin
/// workspace and no identity secret answers `None` for each.
#[tokio::test]
async fn production_plane_hands_each_route_its_deployment_facts() {
    let plane = plane();

    assert_eq!(
        TenantPlane::dashboard(&plane).as_str(),
        format!("{DASHBOARD}/")
    );
    let tenant = TenantPlane::deployment(&plane);
    assert_ne!(TenantPlane::dashboard(&plane).as_str(), tenant);
    // A webhook trigger's address is built from the base the tenant reads.
    assert_eq!(RunnerPlane::deployment(&plane), tenant);
    assert!(IngressPlane::identity_webhook_secret(&plane).is_none());
    assert!(TenantPlane::platform_admin_workspace(&plane).is_none());
    assert!(IngressPlane::platform_admin_workspace(&plane).is_none());
}

/// The wake listener `ServingPlane::new` builds hears the NATS wake ring: a
/// ring published on a thread's subject (`af.thread.<id>.wake`) reaches it. This proves
/// the helper the plane calls, not that the plane hands its result to the
/// run store; that hand-off is one line beside it in `plane/mod.rs`.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn test_the_wake_queue_hears_the_shared_bus() {
    use af_core::id::Uuid7;
    use afd_bus::{Subject, wake::Wake};

    /// Long enough for the listener task to hear a frame the server pushed.
    const HEARD_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

    let (bus, server) = afd_bus::test_util::detached().expect("fixture bus");
    let wake = Wake::default();
    let stop = tokio_util::sync::CancellationToken::new();
    let _listeners = wake.listen(&bus, &stop).await.expect("wake subscriptions");
    let rung = Uuid7::parse("0195b4ba-8d3a-7000-8abc-000000000001").expect("fleet");
    server.publish(&Subject::ThreadWake(rung.clone()), rung.as_str());

    let deadline = tokio::time::Instant::now() + HEARD_WITHIN;
    let mut taken = None;
    while taken.is_none() && tokio::time::Instant::now() < deadline {
        taken = wake.take();
        tokio::task::yield_now().await;
    }
    assert_eq!(
        taken,
        Some(rung),
        "the daemon's wake listener hears the wake ring"
    );
}

/// A private R2 location the operator configured, valid by preflight's rules.
fn checkpoint_storage() -> garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig> {
    garde::Unvalidated::new(afd_fleet::durable_task::storage::CheckpointStorageConfig {
        endpoint: format!("https://{}.r2.cloudflarestorage.com", "a".repeat(32)),
        bucket: "fleet-checkpoints".into(),
        credential_name: "r2_checkpoints".into(),
    })
    .validate()
    .expect("a fixture location preflight accepts")
}

/// Checkpoint storage needs the platform Secrets workspace that holds its
/// credential: with both, native tasks write files to R2; with the location
/// but no workspace there is no vault row to read, so tasks get no store.
#[tokio::test]
async fn native_tasks_store_checkpoints_only_with_a_location_and_an_admin_workspace() {
    const STORE: &str = "R2CheckpointStore(private)";
    let admin = af_core::id::Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011")
        .expect("a fixture identifier");

    let stored = plane_storing(Some(admin), Some(checkpoint_storage()));
    let unowned = plane_storing(None, Some(checkpoint_storage()));

    assert!(format!("{:?}", stored.tasks).contains(STORE));
    assert!(!format!("{:?}", unowned.tasks).contains(STORE));
    assert!(!format!("{:?}", plane().tasks).contains(STORE));
}
