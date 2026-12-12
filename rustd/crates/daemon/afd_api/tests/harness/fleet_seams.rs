//! The fluent configuration a suite reaches for after `Fleet::new`.
//!
//! Split from `fleet.rs` at the file cap, along the line between BUILDING an
//! instance and RECONFIGURING one. That file assembles the two a suite starts
//! from — one over datastores that answer nothing, one over live Postgres — and
//! every method here takes such an instance and swaps one seam in it. A second
//! inherent `impl Fleet` block is all that costs, and the two halves then grow
//! independently: a new dependency lands there, a new seam lands here.

#![expect(
    clippy::disallowed_methods,
    reason = "the harness's clients stand in for production's vendor, Slack and scheduler clients and reach only stubs or nothing; a proxy rule and a deadline are not what the router suites prove"
)]

use afd_connector::{Connectors, Exchange, Grants, PlatformApp};
use afd_cron::{Fire, ScheduleCaps, Schedules as CronSchedules};
use afd_ingress::Ingress;

use super::*;

impl Fleet {
    /// Runs run decision routes over a fully configured native task owner.
    pub(crate) fn with_durable_tasks(
        mut self,
        tasks: afd_fleet::durable_task::DurableTasks,
    ) -> Self {
        self.tasks = tasks;
        self
    }

    /// Uses the same wall-clock era as live database expiry checks.
    pub(crate) const fn at(mut self, now: Timestamp) -> Self {
        self.now = now;
        self
    }

    /// An instance that will carry `streams` at once and no more.
    pub(crate) fn carrying_at_most(mut self, streams: usize) -> Self {
        self.live = Live::detached(StreamLimit::new(streams));
        self
    }

    /// A deployment that has set no active platform default.
    ///
    /// The reset's `UZ-PROVIDER-009` is the only refusal on this surface that
    /// turns on a row the harness cannot otherwise arrange: the default is
    /// global, so an integration lane sharing one database cannot assert its
    /// absence, and over the dead pool the read is a 503 rather than the
    /// `None` the refusal needs. Substituting the one answer reaches the arm
    /// through the real router — see [`super::HarnessProviders`].
    pub(crate) fn without_platform_default(mut self) -> Self {
        self.providers = self.providers.without_platform_default();
        self
    }

    /// Configures or clears the public CLI OAuth discovery payload served by `GET /v1/auth/cli-config`.
    pub(crate) fn with_cli_oauth_config(
        mut self,
        config: Option<afd_api_tenant::services::CliOAuthConfig>,
    ) -> Self {
        self.cli_oauth_config = config;
        self
    }

    /// Runs approval decisions over `database`, notifying through `bus`.
    pub(crate) fn with_approval_queue(mut self, database: Db, bus: afd_bus::Handle) -> Self {
        let ledger = fleet::turns(&database, &bus);
        self.approvals = Inbox::new(database, bus, ledger);
        self
    }

    /// Runs the connect flow over live stores and a vendor a test can answer.
    ///
    /// Three seams move together and none of them is optional. The nonce slot
    /// lives in POSTGRES, so a spend against an unreachable pool proves nothing
    /// about single use. The grant is sealed in the VAULT, so its landing is
    /// only observable over a live pool. And the token exchange posts to the
    /// provider's own endpoint, which no test may reach — `Exchange::pointed_at`
    /// is the seam the crate already carries for exactly this, and pointing it
    /// at a loopback server is what makes a completed connect reachable at all.
    pub(crate) fn with_live_connectors(
        mut self,
        database: Db,
        bus: afd_bus::Handle,
        vendor: String,
    ) -> Self {
        let kek = Arc::new(Kek::from_bytes(FIXTURE_KEK));
        self.connectors = Connectors::new(
            PlatformApp::new(SecretVault::new(
                database.clone(),
                Arc::clone(&kek),
                Entropy::new(),
            )),
            Grants::new(
                SecretVault::new(database.clone(), Arc::clone(&kek), Entropy::new())
                    .with_activity_notices(afd_turns::view::activity::Notices::new(
                        bus,
                        afd_turns::view::activity::DEFAULT_ACTIVITY_NOTICES,
                    )),
                database.clone(),
                Entropy::new(),
            ),
            Exchange::new(reqwest::Client::new()).pointed_at(vendor),
            reqwest::Client::new(),
            database,
            Entropy::new(),
        );
        self
    }

    /// Runs the signed-ingress routes over a live database and `bus`.
    ///
    /// Resolve bindings and secrets through production stores, then commit the
    /// turn. The bus receives the notification after acceptance.
    pub(crate) fn with_live_ingress(mut self, database: Db, bus: afd_bus::Handle) -> Self {
        let kek = Arc::new(Kek::from_bytes(FIXTURE_KEK));
        let ledger = afd_turns::Turns::for_tests(database.clone(), bus);
        self.ingress = HarnessIngress::Unreachable(Box::new(Ingress::new(
            database.clone(),
            SecretVault::new(database, kek, Entropy::new()),
            ledger,
        )));
        self
    }

    /// Admit a schedule fire to the live ledger and notify through `bus`.
    pub(crate) fn with_live_fire(mut self, database: Db, bus: afd_bus::Handle) -> Self {
        let ledger = afd_turns::Turns::for_tests(database.clone(), bus.clone());
        self.schedules = SchedulePlane::new(
            CronSchedules::new(database, Entropy::new()).with_bus(bus),
            Fire::new(ledger),
            Entropy::new(),
        );
        self
    }

    /// Configures per-fleet schedule caps on this live fixture.
    pub(crate) fn with_schedule_caps(mut self, database: Db, caps: ScheduleCaps) -> Self {
        let bus = afd_bus::test_util::unreachable();
        let ledger = afd_turns::Turns::for_tests(database.clone(), bus);
        self.schedules = SchedulePlane::new(
            CronSchedules::new(database, Entropy::new()).with_caps(caps),
            Fire::new(ledger),
            Entropy::new(),
        );
        self
    }

    /// Admit fleet messages to the live ledger and send wake notifications.
    pub(crate) fn with_steering_queue(mut self, database: Db, bus: afd_bus::Handle) -> Self {
        self.steering = Steer::new(afd_turns::Turns::for_tests(database, bus));
        self
    }

    /// Runs stream handlers through `bus`, the one their publishers share.
    pub(crate) fn with_live_bus(self, bus: afd_bus::Handle) -> Self {
        self.with_stream_capacity(bus, DEFAULT_STREAM_CEILING)
    }

    /// An instance reporting `ready` to `/readyz`.
    pub(crate) const fn reporting(mut self, ready: ReadyInputs) -> Self {
        self.ready = ready;
        self
    }

    /// Files a runner row under the digest of `token`.
    pub(crate) fn with_runner(self, token: &str, runner: &Uuid7, live: Liveness) -> Self {
        file_runner(&self.mock_directory, token, runner, live);
        self
    }

    /// A run plane whose memory verbs and mint answer `refusal`, for a case
    /// that proves how those routes render it.
    pub(crate) fn with_run_refusal(mut self, refusal: fn() -> afd_fleet::Error) -> Self {
        self.runs = NoWork::refusing(refusal);
        self
    }

    /// The vendor replies the runner routes should serialize on a successful read.
    pub(crate) fn with_web_replies(
        mut self,
        search: af_wire::web::SearchResponse,
        extract: af_wire::web::ExtractResponse,
    ) -> Self {
        self.runs = NoWork::answering_web(search, extract);
        self
    }

    /// A run plane whose mint succeeds with `token`, for the case that
    /// proves the route writes it into the body and nowhere else.
    pub(crate) fn with_run_minting(mut self, token: &'static str, expires_at: Timestamp) -> Self {
        self.runs = NoWork::minting(token, expires_at);
        self
    }

    /// Registers an active `ak_` API key for `subject` holding `scopes`.
    pub(crate) fn with_person(mut self, key: &str, subject: &str, scopes: ScopeSet) -> Self {
        let who = Subject::new(subject).expect("the fixture subject is not blank");
        let _filed = self.mock_directory.clone().with_subject(&who, tenant());
        let _id = self.api_keys.register_live(key, subject);
        self.capabilities = self.capabilities.with(&who, scopes);
        self
    }

    /// Registers an active `ak_` API key on a live-DB fleet (no Postgres key row).
    pub(crate) fn with_live_api_key(self, raw: &str, subject: &str) -> Self {
        let _id = self.api_keys.register_live(raw, subject);
        self
    }

    /// Shares one `InMemoryApiKeys` backend across multiple routers.
    pub(crate) fn with_shared_api_keys(mut self, api_keys: InMemoryApiKeys) -> Self {
        self.api_keys = api_keys.clone();
        self.authenticator = Planes::with_api_keys(
            self.directory.clone(),
            self.capabilities.clone(),
            MockVerifier::refusing(VerifyError::NotConfigured),
            api_keys,
        );
        self
    }

    /// Configures a signed-in CLI OIDC session (`CliSession`) for `subject`
    /// holding `scopes`. Present any unmarked JWT string (e.g. `eyJ.cli.sig`).
    pub(crate) fn with_terminal(
        mut self,
        _credential: &str,
        subject: &str,
        scopes: ScopeSet,
    ) -> Self {
        let who = Subject::new(subject).expect("the fixture subject is not blank");
        let _filed = self.mock_directory.clone().with_subject(&who, tenant());
        self.capabilities = self.capabilities.with(&who, scopes);
        let claims = afd_auth::verifier::VerifiedClaims {
            subject: who,
            tenant: None,
            workspace_scope: None,
            scope_claim: None,
            is_cli_oauth: true,
        };
        self.authenticator = Planes::with_api_keys(
            self.directory.clone(),
            self.capabilities.clone(),
            MockVerifier::accepting(claims),
            self.api_keys.clone(),
        );
        self
    }

    /// Handle to the in-memory API-key store for revoking or inspecting keys.
    pub(crate) const fn api_key_store(&self) -> &InMemoryApiKeys {
        &self.api_keys
    }

    /// The directory, for a suite that revokes between two requests.
    pub(crate) const fn directory(&self) -> &MockDirectory {
        &self.mock_directory
    }

    /// The capability source, for a suite that narrows a subject.
    pub(crate) const fn capabilities(&self) -> &MockCapabilities {
        &self.capabilities
    }

    /// The run plane's poll log, shared with the router this fleet builds,
    /// so a case taken before `router` reads what the handler handed it.
    pub(crate) fn run_plane(&self) -> NoWork {
        self.runs.clone()
    }

    /// The production router, over this instance.
    /// The writeback log, shared with the router this fleet builds.
    ///
    /// Taken BEFORE `router` consumes the fleet: the seam holds an `Arc`, so
    /// the handle a case keeps and the one the handler writes through are the
    /// same log.
    pub(crate) fn signup_writebacks(&self) -> RecordingWriteback {
        self.signup_writeback.clone()
    }

    /// A writeback seam the case chose — the one that refuses, when a case has
    /// to prove the delivery is still answered after the provider would not
    /// take the write.
    ///
    /// Taken as a value rather than a flag so the log a case reads back is the
    /// one it handed in: build the seam, keep a clone, pass the other here.
    pub(crate) fn with_signup_writeback(mut self, seam: RecordingWriteback) -> Self {
        self.signup_writeback = seam;
        self
    }

    pub(crate) fn router(self) -> Router {
        build(
            Arc::new(self),
            DEFAULT_MAX_IN_FLIGHT,
            afd_http::body::DEFAULT_MAX_REQUEST_BODY_BYTES,
        )
    }

    /// An instance whose ingress ANSWERS, rather than refusing at an acquire.
    ///
    /// The one seam a signed-ingress suite has to arrange: every store in this
    /// harness is the production one over a datastore that is not there, which
    /// proves what these routes refuse and nothing about what they do once a
    /// delivery is believed. See [`stubs_ingress`] on why that arm exists and
    /// what it deliberately does not stand in for.
    pub(crate) fn with_ingress(mut self, scripted: &Arc<Scripted>) -> Self {
        self.ingress = HarnessIngress::Scripted(Arc::clone(scripted));
        self
    }
}
