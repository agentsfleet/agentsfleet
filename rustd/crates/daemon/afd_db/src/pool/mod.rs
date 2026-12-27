//! The pools themselves: one per role, each with its own limits.
//!
//! # The raw pool does not leave this module
//!
//! Invariant 4 of the milestone: every I/O deadline is a `tokio::time::timeout`
//! at the call site, and that is only enforceable if callers cannot reach a
//! `PgPool` and start their own unbounded operation on it. [`Db`] owns the pool
//! privately and is constructed from a [`PoolConfig`] that carries the
//! timeouts, so there is no way to hold a connection source without also
//! holding its limits.
//!
//! # Connecting probes first, then pools
//!
//! A pool cannot tell you why it failed. `PgPoolOptions::connect_with` retries
//! internally until the acquire timeout runs out and then reports
//! `PoolTimedOut` — the same error a busy pool returns — so a refused port, a
//! wrong password and a genuinely exhausted pool all arrive as one variant.
//! An operator paged with "pool exhausted" goes and raises a limit while the
//! database stays down.
//!
//! So [`Db::connect`] opens ONE connection directly first. That call reports
//! what actually happened (`Io`, `Database`, TLS), and only then is the pool
//! built. `test_pool_error_classes` is the proof, and it failed against a dead
//! port until this existed.

use std::sync::{Arc, atomic::AtomicU64};
use std::time::Duration;

use sqlx::postgres::PgPool;

use crate::config::{DbRole, PoolConfig};
use crate::error::Result;

mod acquire;
mod observed;
pub use observed::PoolSnapshot;
mod open;

/// How long a connection may sit idle before the reaper closes it.
///
/// sqlx's own default, written down rather than inherited. The value is
/// load-bearing twice over: `config/mod.rs` explains that the warm floor is
/// established by [`Db::warm`] because sqlx only bootstraps it when THIS and
/// [`MAX_LIFETIME`] are both `None`, and the lazy `connect_lazy_with` below
/// relies on the same fact. An upgrade that changed the default would move the
/// pool between those two regimes without a line of this crate changing; a
/// pinned value cannot.
///
/// Behind `PgBouncer` the pool's sockets face its `client_idle_timeout`, which
/// defaults to zero (never closed), so nothing on the pooler side reaps under
/// this reaper; the checkout ping ([`PING_AFTER_IDLE`]) covers a backend that
/// went away anyway.
// limit: DB05
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_mins(10);

/// How long a connection sits idle before a checkout tests it.
///
/// sqlx's default pings on every checkout: one Sync and its answer, up to 37
/// times a chat whose statements are milliseconds apart. A connection used
/// inside this second goes out untested. A backend lost inside it fails one
/// statement, sqlx discards the connection, and the next checkout dials. A
/// failover idles a pool for longer than this, so a pool coming back from one
/// tests every connection it hands out.
pub(crate) const PING_AFTER_IDLE: Duration = Duration::from_secs(1);

const _: () = assert!(
    PING_AFTER_IDLE.as_millis() < IDLE_TIMEOUT.as_millis(),
    "a connection the reaper would close is never one a checkout skips testing"
);

/// How long a connection may live before the reaper retires it, idle or not.
///
/// sqlx's default, pinned for the reason [`IDLE_TIMEOUT`] gives. Thirty
/// minutes bounds how long a backend that a failover or a resize left behind
/// keeps being reused.
// limit: DB05
pub(crate) const MAX_LIFETIME: Duration = Duration::from_mins(30);

/// One role's connection pool.
#[derive(Debug, Clone)]
pub struct Db {
    role: DbRole,
    pool: PgPool,
    acquire_timeout: Duration,
    /// Kept because `acquire` needs it to tell a full pool from an absent
    /// datastore, and sqlx does not report a pool's configured ceiling back.
    max_connections: u32,
    /// Kept because [`Self::warm`] establishes this floor itself; sqlx cannot
    /// bootstrap it on a lazy pool, and does not report it back either.
    min_connections: u32,
    waiting: Arc<AtomicU64>,
    #[cfg(feature = "test-util")]
    acquires: Arc<AtomicU64>,
}

impl Db {
    /// Opens the pool for `config`'s role, proving the datastore answers.
    ///
    /// # Errors
    /// Returns a datastore-unavailable error when Postgres refuses, is
    /// unreachable, or does not answer within the connect timeout.
    pub async fn connect(config: &PoolConfig) -> Result<Self> {
        let role = config.role();
        let acquire_timeout = config.acquire_timeout();

        // The probe. Its error is the real one — the pool's would not be.
        open::probe(config).await?;
        let builder = open::options(config);

        // Lazy, and deliberately so after measuring the alternative.
        //
        // `connect_with` establishes `min_connections` before returning, which
        // is what a warm pool wants — but sqlx hands it `acquire_timeout` as
        // its deadline, the same number that bounds how long one REQUEST waits,
        // and it opens them one after another. Twelve connections at the
        // 147-337 ms each this lane measures do not fit in two seconds under
        // load, and `Db::connect` failed outright — a process refusing to start
        // where it previously started and warmed as it went.
        //
        // So the pool opens empty and [`Db::warm`] fills it afterwards, on a
        // budget of its own. What is NOT relied on is sqlx filling it: the
        // background bootstrap runs only when `max_lifetime` and
        // `idle_timeout` are both `None`, and [`IDLE_TIMEOUT`] and
        // [`MAX_LIFETIME`] pin both to `Some` — which buys the reaper this
        // pool wants and costs the one-shot warm-up it would otherwise have
        // had.
        let pool = builder.connect_lazy_with(config.connect_options());

        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let role_tag = role.tag();
        let max_connections = config.max_connections();
        let min_connections = config.min_connections();
        let acquire_timeout_ms = acquire_timeout.as_millis();
        {
            let (role, size, warm, event) = (
                &role_tag,
                &max_connections,
                &min_connections,
                &"pool_initialized",
            );
            tracing::info!(role, size, warm, acquire_timeout_ms, event);
        };
        Ok(Self {
            role,
            pool,
            acquire_timeout,
            max_connections,
            min_connections,
            waiting: Arc::new(AtomicU64::new(0)),
            #[cfg(feature = "test-util")]
            acquires: Arc::new(AtomicU64::new(0)),
        })
    }

    /// A pool over a datastore that has NOT been proven to answer.
    ///
    /// Behind `test-util` because production must never hold one: the probe in
    /// [`Db::connect`] is the promise that a boot which returned has a
    /// reachable Postgres, and a constructor that skips it would let a binary
    /// start against a database that is not there.
    ///
    /// What it exists for is the other half of that promise — proving what the
    /// REQUEST path does when the datastore is gone. Every acquire through it
    /// fails, so a suite can drive a real router, through the real handler,
    /// into the transport-class refusal, with no datastore anywhere near the
    /// test. That refusal is the one an authentication failure must never be
    /// confused with (RULE ECL), which makes it worth a seam of its own.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn unreachable(config: &PoolConfig) -> Self {
        Self {
            role: config.role(),
            pool: sqlx::postgres::PgPoolOptions::new()
                .max_connections(config.max_connections())
                .acquire_timeout(config.acquire_timeout())
                .connect_lazy_with(config.connect_options()),
            acquire_timeout: config.acquire_timeout(),
            max_connections: config.max_connections(),
            min_connections: config.min_connections(),
            waiting: Arc::new(AtomicU64::new(0)),
            acquires: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Opens connections up to the configured floor, before traffic needs them.
    ///
    /// # By holding them, not by releasing them
    ///
    /// Acquiring in a loop warms exactly ONE connection: each acquire returns
    /// the connection the previous iteration just released, and the pool never
    /// has a reason to open a second. The floor is only reached by holding
    /// every connection at once, which is what forces the pool to open one more
    /// each time — so this gathers the guards and drops them together.
    ///
    /// # Bounded by each acquire
    ///
    /// Every acquire is bounded by `acquire_timeout`, so a hung server costs
    /// at most one budget before the loop stops. That bound is why
    /// `acquire_timeout` must exceed the handshake: a pool whose establishment
    /// costs more than one acquire budget warms to ZERO, and then serves every
    /// request from an empty pool. See `config::ACQUIRE_TIMEOUT_DEFAULT`.
    ///
    /// # Errors
    /// Never. A pool that could not reach its floor is a slower pool, not a
    /// broken one — the datastore's reachability was already proven by the
    /// probe in [`Self::connect`], and failing boot over a warm-up would trade
    /// the cold start for an outage. The shortfall is returned so the caller
    /// can report it, and logged here so it is visible without one.
    pub async fn warm(&self) -> u32 {
        let target = self.min_connections;
        if target == 0 {
            return 0;
        }

        // Establish target connections concurrently rather than paying N sequential
        // TLS handshakes on boot; keep the first acquire error for diagnostics.
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..target {
            let pool = self.pool.clone();
            set.spawn(async move { pool.acquire().await });
        }
        let mut connections = Vec::with_capacity(usize::try_from(target).unwrap_or_default());
        let mut first_error = None;
        while let Some(joined) = set.join_next().await {
            if let Ok(outcome) = joined {
                match outcome {
                    Ok(connection) => connections.push(connection),
                    Err(source) => {
                        first_error.get_or_insert(source);
                    }
                }
            }
        }
        let held = u32::try_from(connections.len()).unwrap_or(target);
        drop(connections);

        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let role_tag = self.role.tag();
        if held < target {
            let error_code = af_core::error_code::INTERNAL_DB_UNAVAILABLE.as_str();
            let reason = first_error
                .as_ref()
                .map_or_else(|| "pool_warm_incomplete".to_owned(), ToString::to_string);
            {
                let (role, warmed, event) = (&role_tag, &held, &"pool_warm_incomplete");
                tracing::warn!(role, warmed, target, error_code, reason, event);
            };
        } else {
            {
                let (role, warmed, event) = (&role_tag, &held, &"pool_warmed");
                tracing::info!(role, warmed, event);
            };
        }
        held
    }

    /// How many connections the pool currently holds open, idle or checked out.
    ///
    /// The census sqlx keeps, exposed so a test can prove [`Self::warm`]
    /// actually opened something. A configured floor and an established one are
    /// different claims, and only this one can tell them apart.
    #[must_use]
    pub fn size(&self) -> u32 {
        self.pool.size()
    }

    /// The role this pool serves.
    #[must_use]
    pub const fn role(&self) -> DbRole {
        self.role
    }

    /// Whether `self` and `other` draw connections from the same underlying pool.
    #[must_use]
    pub fn same_pool(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.waiting, &other.waiting)
    }

    /// Successful [`Self::acquire`] count on this pool instance alone, isolated
    /// from sibling tests sharing a single-process test binary.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn acquires(&self) -> u64 {
        self.acquires.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Closes the pool and waits for its connections to drain.
    ///
    /// Named rather than left to `Drop`: closing is asynchronous, `Drop` cannot
    /// await, and a pool dropped mid-shutdown abandons connections the server
    /// is still holding open. The daemon's supervisor calls this in stop order.
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use crate::test_util::unreachable_db;

    #[tokio::test]
    async fn same_pool_matches_clones_and_distinguishes_distinct_pools() {
        let first = unreachable_db();
        let cloned = first.clone();
        let second = unreachable_db();
        assert!(first.same_pool(&cloned));
        assert!(!first.same_pool(&second));
        assert_eq!(first.acquires(), 0);
        assert_eq!(cloned.acquires(), 0);
    }
}
