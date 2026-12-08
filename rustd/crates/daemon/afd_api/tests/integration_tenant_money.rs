//! Priced catalogue and billing reads over the migrated schema.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use crate::harness;
use af_core::id::Uuid7;

use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{ApiKeySeed, ModelSeed, TenantSeed, TestDatabase, WalletSeed, mint_id};
use http::{Method, StatusCode, header};
use serde_json::Value;

use self::harness::{Fleet, exchange, items, json_body, send, send_with_headers};

const SUBJECT: &str = "user_live_money_catalogue";
const BALANCE: i64 = 42_000;
/// What the fixture's two seeded charge rows cost, 7 nanos each: writing a
/// line debits its payer's wallet, so the balance reads this much less.
const SEEDED_SPEND: i64 = 14;

/// The instant every seeded line is written at.
///
/// `billing.usage_events` is append-only, so a tie is seeded, never stamped
/// after: one instant makes a charge page order by UUID alone.
const LINE_WRITTEN_AT: f64 = 101.0;

/// The caller's wallet, and the first page of its charges, one row long.
const BILLING: &str = "/v1/tenants/me/billing";
const FIRST_CHARGE: &str = "/v1/tenants/me/billing/charges?limit=1";

/// The fleet the seeded charges name, and the name they captured.
///
/// Neither row has a `fleet.fleets` row behind it, which is the state slot 915
/// made writable: `fleet_id` stopped being a foreign key, so a charge may name
/// a fleet that is gone. Distinct from each other on purpose — a handler that
/// mapped the identifier into the name field would pass an equality check
/// against a single value.
const CHARGED_FLEET: &str = "01990000-0000-7000-8000-0000000000f1";
/// That fleet's name as the charge captured it.
const CHARGED_FLEET_NAME: &str = "deploy-bot";

#[tokio::test]
async fn catalogue_and_billing_reads_page_real_rows() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .router();

    exercise_catalogue(&router, &fixture).await;
    exercise_billing(&router, &fixture).await;
    fixture.cleanup().await;
}

async fn exercise_catalogue(router: &axum::Router, fixture: &Fixture) {
    let path = format!("/v1/models?provider={}&limit=1", fixture.provider);
    let first = send(router, Method::GET, &path, Some(&fixture.token), "").await;
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first
        .headers()
        .get(header::ETAG)
        .expect("a catalogue answer has a validator")
        .to_str()
        .expect("the validator is visible ASCII")
        .to_owned();
    let first = json_body(first).await;
    assert_eq!(models(&first).len(), 1);
    assert_eq!(first.get("total"), Some(&Value::Null));
    let cursor = text(&first, "next_cursor").to_owned();

    let unchanged = send_with_headers(
        router,
        Method::GET,
        &path,
        Some(&fixture.token),
        "",
        &[(header::IF_NONE_MATCH, &etag)],
    )
    .await;
    assert_eq!(unchanged.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(
        unchanged
            .headers()
            .get(header::ETAG)
            .and_then(|value| value.to_str().ok()),
        Some(etag.as_str())
    );

    let next = send(
        router,
        Method::GET,
        &format!("{path}&starting_after={cursor}"),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(next.status(), StatusCode::OK);
    let next = json_body(next).await;
    assert_eq!(models(&next).len(), 1);
    assert_eq!(next.get("next_cursor"), Some(&Value::Null));
}

async fn exercise_billing(router: &axum::Router, fixture: &Fixture) {
    assert_wallet_reads_its_balance(router, fixture, SEEDED_SPEND).await;
    assert_charges_page_through(router, fixture).await;

    fixture.remove_wallet().await;
    let missing = send(router, Method::GET, BILLING, Some(&fixture.token), "").await;
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

/// The wallet answers its seeded balance less the `spent` its seeded lines
/// debited as they were written, and is not exhausted.
async fn assert_wallet_reads_its_balance(router: &axum::Router, fixture: &Fixture, spent: i64) {
    let (status, wallet) = exchange(router, Method::GET, BILLING, Some(&fixture.token), "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        wallet.get("balance_nanos").and_then(Value::as_str),
        Some((BALANCE - spent).to_string().as_str())
    );
    assert_eq!(
        wallet.get("is_exhausted").and_then(Value::as_bool),
        Some(false)
    );
}

/// Both pages of charges hold one row each, and each names its fleet.
async fn assert_charges_page_through(router: &axum::Router, fixture: &Fixture) {
    let token = Some(fixture.token.as_str());
    let (status, first) = exchange(router, Method::GET, FIRST_CHARGE, token, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(items(&first).len(), 1);
    assert_charge_names_its_fleet(first_item(&first));
    let cursor = text(&first, "next_cursor");

    let resumed = format!("{FIRST_CHARGE}&cursor={cursor}");
    let (status, next) = exchange(router, Method::GET, &resumed, token, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(items(&next).len(), 1);
    // The resumed page applies the cursor boundary to the shared projection.
    // Asserting only the first page leaves that boundary unproven.
    assert_charge_names_its_fleet(first_item(&next));
}

/// The page's first charge, which every caller here has already counted.
fn first_item(document: &Value) -> &Value {
    items(document)
        .first()
        .expect("the caller asserted this page holds one item")
}

/// One charge on the wire still names the fleet it was incurred by.
///
/// Both fields, and they are checked against DIFFERENT expected values because
/// the handler assembles them on adjacent lines from adjacent struct fields —
/// `fleet_name: row.fleet_id` is the slip this shape catches and a single
/// presence check does not. Omitting the field outright is already a compile
/// error, since `ChargeSummary` has no `Default`.
fn assert_charge_names_its_fleet(charge: &Value) {
    assert_eq!(
        charge.get("fleet_id").and_then(Value::as_str),
        Some(CHARGED_FLEET),
        "a charge must carry the fleet it was incurred by, whether or not that \
         fleet still exists"
    );
    assert_eq!(
        charge.get("fleet_name").and_then(Value::as_str),
        Some(CHARGED_FLEET_NAME),
        "a charge must carry the name captured when it was written"
    );
}

/// The rows a catalogue page carries: the one envelope that names them
/// `models` rather than `items`.
fn models(document: &Value) -> &[Value] {
    document
        .get("models")
        .and_then(Value::as_array)
        .expect("a catalogue page carries its models")
}

fn text<'value>(document: &'value Value, field: &str) -> &'value str {
    document
        .get(field)
        .and_then(Value::as_str)
        .expect("the response field is a string")
}

struct Fixture {
    lane: TestDatabase,
    /// The pool the routes under test run on: production's API login.
    database: Db,
    /// The lane owner's pool. Seeding and cleanup write rows `api_runtime`
    /// may not, so they never borrow the API login's grants.
    migrator: Db,
    tenant: Uuid7,
    key: Uuid7,
    token: String,
    provider: String,
    model_rows: [Uuid7; 2],
    ledger_rows: [Uuid7; 2],
}

impl Fixture {
    async fn create() -> Self {
        let lane = TestDatabase::shared();
        let tenant = mint_id();
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            migrator: lane.open(DbRole::Migrator, &[]).await,
            provider: format!("live{}", tenant.as_str().replace('-', "")),
            tenant,
            key: mint_id(),
            token: format!("agt_t{token_bits}"),
            model_rows: [mint_id(), mint_id()],
            ledger_rows: [mint_id(), mint_id()],
            lane,
        }
    }

    async fn seed(&self) {
        let digest = Digest::of(&Presented::new(&self.token).expect("the token is valid"));
        let mut connection = self.migrator.acquire().await.expect("a seeding connection");
        TenantSeed::new(&self.tenant)
            .name("Money lifecycle")
            .insert(&mut *connection)
            .await
            .expect("the authenticated tenant seeds");
        ApiKeySeed::new(&self.key, &self.tenant, digest.as_str(), SUBJECT)
            .insert(&mut *connection)
            .await
            .expect("its API key seeds");
        WalletSeed::new(&self.tenant, BALANCE)
            .insert(&mut *connection)
            .await
            .expect("its wallet seeds");

        for (index, id) in self.model_rows.iter().enumerate() {
            ModelSeed::new(id, &self.provider, &format!("model-{index}"), 200_000)
                .rates(5, 1, 25)
                .insert(&mut *connection)
                .await
                .expect("the priced model seeds");
        }

        let charged_fleet = Uuid7::parse(CHARGED_FLEET).expect("the charged fleet is a UUIDv7");
        for (index, id) in self.ledger_rows.iter().enumerate() {
            let instant = 100_f64 + f64::from(u32::try_from(index).unwrap_or_default());
            sqlx::query(
                "INSERT INTO billing.usage_events \
                   (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, \
                    turn_id, provider, model, posture, requested_at, input_token_count, \
                    cached_input_token_count, cache_write_token_count, \
                    cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, \
                    runtime_ms, unpriced_token_count, charged_nanos, created_at) \
                 VALUES ($1, $1, 0, 'model', $2, $2, $6, $7, \
                         $3, 'anthropic', $4, 'platform', to_timestamp($5), 11, 2, 0, 0, 0, 13, \
                         17, 0, 7, to_timestamp($8))",
            )
            .bind(id)
            .bind(&self.tenant)
            .bind(mint_id())
            .bind(format!("model-{index}"))
            .bind(instant)
            .bind(&charged_fleet)
            .bind(CHARGED_FLEET_NAME)
            .bind(LINE_WRITTEN_AT)
            .execute(&mut *connection)
            .await
            .expect("the charge row seeds");
        }
        drop(connection);
        afd_billing::settler::settle_all(&self.database, af_core::clock::now())
            .await
            .expect("seeded charge rows settle");
    }

    async fn remove_wallet(&self) {
        let mut connection = self.migrator.acquire().await.expect("a seeding connection");
        sqlx::query("DELETE FROM billing.wallets WHERE tenant_id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the wallet can be removed for the invariant proof");
    }

    async fn cleanup(self) {
        let mut connection = self.migrator.acquire().await.expect("a seeding connection");
        sqlx::query("DELETE FROM billing.usage_events WHERE tenant_id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped ledger cleans up");
        sqlx::query("DELETE FROM model.platform_models WHERE provider = $1")
            .bind(&self.provider)
            .execute(&mut *connection)
            .await
            .expect("the scoped catalogue cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped tenant cleans up");
        drop(connection);
        drop(self.database);
        drop(self.migrator);
        self.lane.cleanup().await;
    }
}
