//! The run store: one pool, one entropy source, and the verbs over both.
//!
//! The same shape as [`afd_runner::Runners`], for the same reason. A set of
//! free functions taking `&Db` would read fine and give away the property this
//! crate is built on: `Runs::pool` is `pub(crate)`, so nothing outside can
//! run a statement that is not in [`crate::run::sql`], and that module stays
//! the one place a reviewer reads every statement the plane runs.
//!
//! So the pool is OWNED here and the verbs are methods, split one concern per
//! file — [`super::affinity`] is the assignment and the fence, and the modules
//! beside it add the gates and the row.

use af_crypto::entropy::Entropy;
use afd_bus::{Handle, wake::Wake};
use afd_db::Db;

/// Queue selection, run writes and owed answers use Postgres. The bus
/// carries the live tail and the disposable notifications.
#[derive(Debug, Clone)]
pub struct Runs {
    pub(super) workspace_mcp: Option<std::sync::Arc<afd_connector::mcp::McpServers>>,
    pub(super) web: super::web::Web,
    pub(super) notify: super::notify::NotifyRuntime,
    clock: afd_runner::timing::RunClock,
    resume_from_checkpoint: bool,
    database: Db,
    bus: Handle,
    entropy: Entropy,
    wake: Wake,
    ticket: Option<afd_runner::capacity::choice::Ticket>,
    /// Free workers the runner advertised for the pass this store serves.
    credits: usize,
    /// Stored decision revisions already logged as unreadable, shared by every
    /// clone, so each is logged once.
    unreadable_profiles:
        std::sync::Arc<std::sync::Mutex<std::collections::HashSet<af_core::id::Uuid7>>>,
    authority: Option<afd_runner::capacity::authority::Authority>,
    /// Price books by model and catalogue version, shared by every clone of
    /// this store.
    prices: crate::run::cache::PriceBooks,
    /// The deployment's approval queue, through which a workspace's own
    /// connection answers a fleet's card for that connection; `None` leaves
    /// every card to a person. One pointer wide, as the caches are.
    approvals: Option<std::sync::Arc<afd_approval::Inbox>>,
    /// The deployment's run-plane settings; one pointer wide, as the
    /// caches are, because this store rides inside futures.
    limits: std::sync::Arc<crate::run::RunLimits>,
}

impl Runs {
    pub(crate) const fn clock(&self) -> afd_runner::timing::RunClock {
        self.clock
    }

    /// Shares the connector service that refreshes hosted OAuth grants before a run.
    #[must_use]
    pub fn with_workspace_mcp(mut self, servers: afd_connector::mcp::McpServers) -> Self {
        self.workspace_mcp = Some(std::sync::Arc::new(servers));
        self
    }

    /// Uses the deployment clock validated before startup.
    #[must_use]
    pub fn with_clock(mut self, clock: afd_runner::timing::RunClock) -> Self {
        self.clock = clock;
        self
    }

    /// Gate retries of ordinary turns carrying a committed checkpoint.
    #[must_use]
    pub fn with_checkpoint_resume(mut self, enabled: bool) -> Self {
        self.resume_from_checkpoint = enabled;
        self
    }

    /// Whether this replica may reassign an ordinary checkpointed turn.
    #[must_use]
    pub const fn checkpoint_resume_enabled(&self) -> bool {
        self.resume_from_checkpoint
    }

    /// A store reading and writing through `database`, announcing on `bus`.
    #[must_use]
    pub fn new(database: Db, bus: Handle, entropy: Entropy) -> Self {
        Self {
            workspace_mcp: None,
            web: super::web::Web::default(),
            notify: super::notify::NotifyRuntime::default(),
            clock: afd_runner::timing::RunClock::default(),
            resume_from_checkpoint: true,
            database,
            bus,
            entropy,
            wake: Wake::default(),
            ticket: None,
            credits: 0,
            unreadable_profiles: std::sync::Arc::default(),
            authority: None,
            prices: crate::run::cache::PriceBooks::default(),
            limits: std::sync::Arc::default(),
            approvals: None,
        }
    }

    /// Uses the deployment's run-plane settings, sizing this store's caches
    /// from them. Call before the store is cloned: the caches are shared by
    /// every clone made after.
    #[must_use]
    pub fn with_limits(mut self, limits: crate::run::RunLimits) -> Self {
        self.prices = crate::run::cache::PriceBooks::with_capacity(limits.price_book_cache_count);
        self.limits = std::sync::Arc::new(limits);
        self
    }

    /// The deployment's run-plane settings.
    #[must_use]
    pub fn limits(&self) -> &crate::run::RunLimits {
        &self.limits
    }

    /// The price books this replica holds, by model and catalogue version.
    pub(crate) const fn prices(&self) -> &crate::run::cache::PriceBooks {
        &self.prices
    }

    /// Bind streamed run operations to the credential and owner acquired at opening.
    #[must_use]
    pub fn for_connection(mut self, authority: afd_runner::capacity::authority::Authority) -> Self {
        self.authority = Some(authority);
        self
    }

    /// Lock the runner row through this transaction and count its occupied
    /// workers, and the idle parks `work` reports. Stream grants also recheck
    /// the opening credential and connection owner.
    pub(crate) async fn lock_host_capacity(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        runner: &af_core::id::Uuid7,
        work: afd_runner::capacity::Work<'_>,
        work_tenant: Option<&af_core::id::Uuid7>,
    ) -> crate::Result<Option<afd_runner::capacity::Capacity>> {
        Ok(match &self.authority {
            Some(authority) => {
                afd_runner::capacity::lock(tx, (runner, authority), work, work_tenant).await?
            }
            None => afd_runner::capacity::lock(tx, runner, work, work_tenant).await?,
        })
    }

    /// Whether this store serves a stream connection, which must prove its
    /// credential and connection on every host statement.
    pub(crate) const fn connected(&self) -> bool {
        self.authority.is_some()
    }

    /// The bound host-connection identifier, when serving a live runner stream.
    pub(crate) fn active_connection(&self) -> Option<&af_core::id::Uuid7> {
        self.authority
            .as_ref()
            .map(afd_runner::capacity::authority::Authority::connection)
    }

    /// The connection's proof for `runner`: its credential digest and
    /// connection, or none for a trusted domain call.
    pub(crate) fn host_proof<'a>(
        &'a self,
        runner: &'a af_core::id::Uuid7,
    ) -> (Option<&'a str>, Option<&'a af_core::id::Uuid7>) {
        let (_runner, digest, connection) = self.authority.as_ref().map_or_else(
            || afd_runner::capacity::proof(runner),
            |authority| afd_runner::capacity::proof((runner, authority)),
        );
        (digest, connection)
    }

    /// Lock the runner row and prove its owner, leaving the census to the
    /// fleet issue's guarded insert.
    pub(crate) async fn lock_host(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        runner: &af_core::id::Uuid7,
        work_tenant: &af_core::id::Uuid7,
    ) -> crate::Result<Option<afd_runner::capacity::Held>> {
        let work = Some(work_tenant);
        Ok(match &self.authority {
            Some(authority) => {
                afd_runner::capacity::lock_host(tx, (runner, authority), work).await?
            }
            None => afd_runner::capacity::lock_host(tx, runner, work).await?,
        })
    }

    pub(super) const fn with_ticket(
        mut self,
        ticket: Option<afd_runner::capacity::choice::Ticket>,
    ) -> Self {
        self.ticket = ticket;
        self
    }

    pub(super) const fn ticket(&self) -> Option<afd_runner::capacity::choice::Ticket> {
        self.ticket
    }

    pub(super) const fn with_credits(mut self, credits: usize) -> Self {
        self.credits = credits;
        self
    }

    /// The decision revisions already logged as unreadable.
    pub(super) fn unreadable_profiles(
        &self,
    ) -> &std::sync::Mutex<std::collections::HashSet<af_core::id::Uuid7>> {
        &self.unreadable_profiles
    }

    /// Free workers the runner advertised for this pass; none for a call no
    /// runner made.
    pub(super) const fn credits(&self) -> usize {
        self.credits
    }

    /// Lets a workspace's own connection answer a fleet's card for it: the
    /// queue a person's Approve goes through.
    #[must_use]
    pub fn with_approvals(mut self, approvals: afd_approval::Inbox) -> Self {
        self.approvals = Some(std::sync::Arc::new(approvals));
        self
    }

    /// The approval queue, when the deployment wired one.
    pub(crate) fn approvals(&self) -> Option<&afd_approval::Inbox> {
        self.approvals.as_deref()
    }

    /// Share the replica's notification queue with placement and scheduling.
    #[must_use]
    pub fn with_wake(mut self, wake: Wake) -> Self {
        self.wake = wake;
        self
    }

    /// The entropy source, for the sibling module that mints a run's
    /// identifiers.
    ///
    /// `pub(crate)` for the same reason [`Runs::pool`] is.
    pub(crate) const fn entropy(&self) -> &Entropy {
        &self.entropy
    }

    /// A turn ledger bound to this store's pool, bus, and entropy.
    pub(crate) fn turns(&self) -> afd_turns::Turns {
        afd_turns::Turns::new(
            self.database.clone(),
            self.bus.clone(),
            self.entropy.clone(),
        )
    }

    /// Recent-work reminders supplement the authoritative candidate read.
    #[must_use]
    pub const fn wake(&self) -> &Wake {
        &self.wake
    }

    /// The fleet event streams, bound to this store's connection.
    pub(crate) fn streams(&self) -> Handle {
        self.bus.clone()
    }

    /// The pool this store reads through, for the sibling modules that add
    /// verbs to [`Runs`] in their own files.
    ///
    /// `pub(crate)`, not `pub`: the pool is an implementation detail of this
    /// crate, and handing it out would let a caller run a statement that is not
    /// in [`crate::sql`].
    pub(crate) const fn pool(&self) -> &Db {
        &self.database
    }
}
