//! Headless `IDENTITY_PROVIDER=rauthy` daemon harness (zero `CLERK_*` variables)
//! and isolated database seeding helpers.

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use agentsfleetd::identity::Timing;
use agentsfleetd::serve::{BootFailure, Booted, boot, boot_with_identity_timing};
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;

use crate::test_integration_cli_oauth_and_vault::{AUDIENCE, GOOD_KEK, direct_client};

/// Decodes a JWT's JSON header (`part 0`).
pub(super) fn jwt_header(token: &str) -> Value {
    let raw = token.split('.').next().expect("JWT header segment");
    let bytes = URL_SAFE_NO_PAD.decode(raw).expect("base64url header");
    serde_json::from_slice(&bytes).expect("JSON header")
}

/// Creates a fresh migrated database isolated for one test.
pub(super) async fn own_database() -> TestDatabase {
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("the database migrates");
    owner.close().await;
    lane
}

/// Seeds one tenant, workspace, user, and active fleet for `subject`.
pub(super) async fn seed_subject_fleet(
    lane: &TestDatabase,
    subject: &str,
) -> (Uuid7, Uuid7, Uuid7) {
    let owner = lane.open(DbRole::Migrator, &[]).await;
    let (tenant, user, workspace, fleet) = (mint_id(), mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    UserSeed::new(&user, &tenant, subject, &format!("u-{user}@selfhost.test"))
        .insert(&mut *conn)
        .await
        .expect("user");
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);
    owner.close().await;
    (tenant, workspace, fleet)
}

/// A real `agentsfleetd` booted with `IDENTITY_PROVIDER=rauthy` and zero `CLERK_*`.
#[derive(Debug)]
pub(super) struct RauthyDaemon {
    pub(super) lane: TestDatabase,
    supervisor: Supervisor,
    pub(super) booted: Booted,
    pub(super) client: reqwest::Client,
    pub(super) base: String,
}

impl RauthyDaemon {
    pub(super) async fn try_start(
        lane: TestDatabase,
        extra: &[(&str, &str)],
        timing: Option<Timing>,
    ) -> Result<Self, (BootFailure, TestDatabase)> {
        install_subscriber();
        let api_url = lane.api_url();
        let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
        let pairs: Vec<_> = [
            ("DATABASE_URL_API", api_url.as_str()),
            ("NATS_URL", nats.as_str()),
            ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
            ("IDENTITY_PROVIDER", "rauthy"),
            ("OIDC_AUDIENCE", AUDIENCE),
        ]
        .into_iter()
        .chain(agentsfleetd::test_util::runner_stream::environment())
        .chain(extra.iter().copied())
        .collect();
        let env = MapEnv::from_pairs(pairs);
        let mut supervisor = Supervisor::new();
        let result = match timing {
            Some(timing) => boot_with_identity_timing(&env, 0, &mut supervisor, timing).await,
            None => boot(&env, 0, &mut supervisor).await,
        };
        match result {
            Ok(booted) => {
                let base = format!("http://{}", booted.address);
                Ok(Self {
                    lane,
                    supervisor,
                    booted,
                    client: direct_client(),
                    base,
                })
            }
            Err(err) => Err((err, lane)),
        }
    }

    pub(super) async fn start(
        lane: TestDatabase,
        extra: &[(&str, &str)],
        timing: Option<Timing>,
    ) -> Self {
        Self::try_start(lane, extra, timing)
            .await
            .expect("Rauthy-mode daemon boots")
    }

    pub(super) async fn shutdown(self) {
        assert!(self.supervisor.shutdown().await.is_clean());
        drop(self.booted);
        self.lane.cleanup().await;
    }
}
