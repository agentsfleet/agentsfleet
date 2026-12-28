//! Statement and pool-checkout cost of runner credential minting.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_crypto::entropy::Entropy;
use afd_credential::credential::{Ask, Broker, Exchanger, Minted, Outcome};
use afd_credential::secrets::app::{AppCredential, Registry};
use afd_db::test_util::statements::{Window, counted_database};
use zeroize::Zeroizing;

use super::*;
use crate::requests;

const COUNTED_TOKEN: &str = "ghs_cost_counted";

#[derive(Debug, Default)]
struct Counting(AtomicUsize);

impl Exchanger for Counting {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn AppCredential,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Outcome::Ok(Minted {
            token: Zeroizing::new(COUNTED_TOKEN.to_owned()),
            expires_at: af_core::clock::after(af_core::clock::now(), RUN_WINDOW),
            rotated_refresh_token: None,
            edits_workflows: false,
        })))
    }
}

fn fresh_installation() -> String {
    let mut bytes = [0u8; 4];
    Entropy::new()
        .fill(&mut bytes)
        .expect("the host provides entropy");
    u32::from_be_bytes(bytes).max(1).to_string()
}

async fn seed_connection(fixtures: &Fixtures, workspace: &Uuid7, installation: &str) {
    let tenant = fixtures.tenant_of(workspace).await;
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query(
        "INSERT INTO app.connections
           (id, provider, external_account_id, tenant_id, created_at, updated_at)
         VALUES ($1, $2, $3, $4, now(), now())",
    )
    .bind(mint_id())
    .bind(CONNECTOR_GITHUB)
    .bind(installation)
    .bind(&tenant)
    .execute(&mut *connection)
    .await
    .expect("the routing row must insert");
}

fn counting_plane(fixtures: &Fixtures) -> (afd_fleet::run::RunService, Arc<Counting>) {
    let counting = Arc::new(Counting::default());
    let plane = afd_fleet::run::RunService {
        durable_task_reports: None,
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::clone(&counting) as Arc<dyn Exchanger>,
        )),
        ..fixtures.plane()
    };
    (plane, counting)
}

async fn assert_github_mint_cost(fixtures: &Fixtures, owner_db: &afd_db::Db, target: &Bound) {
    let (plane, counting) = counting_plane(fixtures);
    let pool = &fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner_db).await;
    let minted = plane
        .mint(
            &target.runner,
            &requests::mint(target.run.as_str(), 5, CONNECTOR_GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect("connected GitHub App installation mints");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;

    assert_eq!(minted.token.as_str(), COUNTED_TOKEN);
    assert_eq!(counting.0.load(Ordering::SeqCst), 1);
    // 4 -> 2 SQL (select_run_scope_for_mint + vault.tenant_secrets), 3 -> 2 acquires.
    assert_eq!(acquires, 2, "{:?}", ran.statements());
    assert_eq!(ran.total(), 2, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);
    assert_eq!(ran.calls_containing("SELECT EXISTS"), 0);
    assert_eq!(ran.calls_containing("fleet.access_restrictions"), 1);
}

async fn assert_non_github_mint_cost(fixtures: &Fixtures, owner_db: &afd_db::Db, target: &Bound) {
    let pool = &fixtures.database;

    // Static handle mints through the default exchanger without touching `app.connections`.
    let acq_before = pool.acquires();
    let window = Window::open(owner_db).await;
    let minted = fixtures
        .plane()
        .mint(
            &target.runner,
            &requests::mint(target.run.as_str(), 5, CONNECTOR_STATIC),
            fixtures.enrolled_at(),
        )
        .await
        .expect("static connector mints");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert_eq!(minted.token.as_str(), OWNER_TOKEN);
    // 3 -> 2 SQL (select_run_scope_for_mint + vault.tenant_secrets), 2 acquires.
    assert_eq!(acquires, 2, "{:?}", ran.statements());
    assert_eq!(ran.total(), 2, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);

    // OAuth refresh connector (Zoho) also folds restrictions into scope read: 3 -> 2 SQL.
    let (plane, counting) = counting_plane(fixtures);
    let acq_before = pool.acquires();
    let window = Window::open(owner_db).await;
    let minted = plane
        .mint(
            &target.runner,
            &requests::mint(target.run.as_str(), 5, CONNECTOR_ZOHO),
            fixtures.enrolled_at(),
        )
        .await
        .expect("zoho refresh connector mints");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert_eq!(minted.token.as_str(), COUNTED_TOKEN);
    assert_eq!(counting.0.load(Ordering::SeqCst), 1);
    assert_eq!(acquires, 2, "{:?}", ran.statements());
    assert_eq!(ran.total(), 2, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 1);
}

async fn assert_restricted_mint_cost(fixtures: &Fixtures, owner_db: &afd_db::Db, target: &Bound) {
    seed_restriction(fixtures, &target.fleet, CONNECTOR_GITHUB).await;
    let (plane, counting) = counting_plane(fixtures);
    let pool = &fixtures.database;
    let acq_before = pool.acquires();
    let window = Window::open(owner_db).await;
    let refused = plane
        .mint(
            &target.runner,
            &requests::mint(target.run.as_str(), 5, CONNECTOR_GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect_err("restricted GitHub mint must fail before vault read");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert_eq!(refused.code(), error_code::ACCESS_RESTRICTED);
    assert_eq!(counting.0.load(Ordering::SeqCst), 0);
    assert_eq!(acquires, 1, "{:?}", ran.statements());
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("vault.tenant_secrets"), 0);
}

async fn assert_forged_fallback_cost(fixtures: &Fixtures, owner_db: &afd_db::Db) {
    // A handle whose installation is absent from prefetched `held_accounts`
    // falls back to `holds_install` and fails closed.
    let (plane, counting) = counting_plane(fixtures);
    let pool = &fixtures.database;
    let unrouted = bound(fixtures).await;
    let forged_id = fresh_installation();
    seed_handle(
        fixtures,
        &unrouted.workspace,
        CONNECTOR_GITHUB,
        &format!(r#"{{"app":"github","installation_id":"{forged_id}"}}"#),
    )
    .await;
    let acq_before = pool.acquires();
    let window = Window::open(owner_db).await;
    let refused = plane
        .mint(
            &unrouted.runner,
            &requests::mint(unrouted.run.as_str(), 5, CONNECTOR_GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect_err("unowned installation falls back to holds_install and refuses");
    let ran = window.close().await;
    let acquires = pool.acquires() - acq_before;
    assert_eq!(refused.code(), error_code::GH_RECONNECT_REQUIRED);
    assert_eq!(counting.0.load(Ordering::SeqCst), 0);
    assert_eq!(acquires, 3, "{:?}", ran.statements());
    assert_eq!(ran.total(), 3, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("SELECT EXISTS"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_credential_mint_statement_and_acquire_cost() {
    support::install_subscriber();
    let (lane, owner_db) = counted_database().await;
    let fixtures = Fixtures::create_in(lane.shared_handle()).await;
    let target = bound(&fixtures).await;
    let install = fresh_installation();
    seed_handle(
        &fixtures,
        &target.workspace,
        CONNECTOR_GITHUB,
        &format!(r#"{{"app":"github","installation_id":"{install}"}}"#),
    )
    .await;
    seed_connection(&fixtures, &target.workspace, &install).await;
    seed_handle(
        &fixtures,
        &target.workspace,
        CONNECTOR_STATIC,
        &format!(r#"{{"app":"static","token":"{OWNER_TOKEN}"}}"#),
    )
    .await;
    seed_handle(
        &fixtures,
        &target.workspace,
        CONNECTOR_ZOHO,
        r#"{"app":"zoho","refresh_token":"rt","accounts_base":"https://accounts.zoho.eu"}"#,
    )
    .await;

    assert_github_mint_cost(&fixtures, &owner_db, &target).await;
    assert_non_github_mint_cost(&fixtures, &owner_db, &target).await;
    assert_restricted_mint_cost(&fixtures, &owner_db, &target).await;
    assert_forged_fallback_cost(&fixtures, &owner_db).await;

    owner_db.close().await;
    fixtures.cleanup().await;
    lane.cleanup().await;
}
