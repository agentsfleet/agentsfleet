//! The saturation population: fleets chat tenants start with a first
//! message, ready fleets beside them, and hosts that hold several runs at once.
//!
//! # Seeded in the order the keys and the paths require
//!
//! 1. One tenant, workspace and owner per chat tenant, each funded deep, so
//!    no wallet gate answers instead of the path under measurement.
//! 2. The platform default every create names, sealed into the first chat
//!    tenant's workspace: `Creations::create` refuses a model it cannot
//!    resolve.
//! 3. The chat fleets, through `Creations::create` itself, each with its
//!    queued first turn — the state a person sending a first message leaves.
//! 4. One ready fleet per `BENCH_FLEETS`, its event admitted the way ingress
//!    admits it, so a poll alternates between both kinds as it does in
//!    production.
//! 5. The hosts, each declaring [`WORKERS`] workers.

use std::sync::Arc;

use af_core::clock;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_wire::turn::TurnKind;
use afd_api_wire::fleet::CreateFleetRequest;
use afd_credential::provider::PLATFORM_MODEL_REF;
use afd_db::test_util::{UserSeed, WalletSeed};
use afd_fleet_lifecycle::{Access, Creations};

use crate::datastores::Datastores;
use crate::error::{Result, create_faulted, seed_refused};
use crate::fixture::{FixtureLedger, RunPrefix};
use crate::lane::runs::Parameters;
use crate::lane::runs::drain::platform;
use crate::lane::runs::seed::{self, ROWS_PER_FLEET, ROWS_PER_RUNNER, SEEDED_AT, SeededFleet};

/// Where the saturation shape's identifiers start, clear of the drain's and
/// the contended window's.
pub(super) const INDEX_BASE: u64 = 0x2000_0000;

/// Tenants whose first messages compete for one poll.
///
/// Several, because the assignment this shape exists to measure walks candidates
/// across tenants, and one tenant would never show one stalling another.
pub(super) const TENANTS: u64 = 5;

/// Fleets each chat tenant starts with a first message.
const CHATS_PER_TENANT: u64 = 8;

/// Concurrent workers each saturation host declares.
///
/// Above one so a host holding an unreported chat run keeps polling, and
/// the window stays contended rather than going busy after one run each.
pub(super) const WORKERS: u32 = 4;

/// A balance no saturation run can spend.
const DEEP_POOL_NANOS: i64 = 1_000_000_000_000;

/// Identifier kind for a chat tenant's owner, apart from the seed's and the
/// platform row's.
const KIND_USER: u32 = 5;

/// The text every seeded chat message carries.
///
/// Generated, never a tenant's words, for the reason the seed's request body
/// gives (RULE PRI).
const MESSAGE: &str = "bench";

/// Suffix of the shape's placement tag.
const TAG_SUFFIX: &str = "saturation-tag";

/// Suffix of a saturation host's id.
const HOST_SUFFIX: &str = "saturation-host";

/// Rows a chat tenant inserts that the prefix sweep counts: its tenant,
/// workspace and fleet. The owner, wallet and created fleets cascade with
/// them.
const ROWS_PER_CHAT_TENANT: u64 = ROWS_PER_FLEET;

/// What the shape seeded, and what it must release itself.
#[derive(Debug)]
pub(super) struct Staged {
    /// The chat tenants, their workspaces and their (idle) fleets.
    pub(super) tenants: Vec<SeededFleet>,
    /// The ready fleets, one event each.
    pub(super) fleets: Vec<SeededFleet>,
    /// Queued first messages, one per created fleet.
    pub(super) messages: u64,
    /// Hosts holding one native session each.
    pub(super) runners: Vec<seed::RunnerIdentity>,
}

impl Staged {
    /// Runs the window can issue: one per queued message and one per event,
    /// but no more than the hosts have workers, because nothing is reported
    /// and a full host takes no more. Whichever runs out first ends the window,
    /// so a rate is never runs divided by a deadline spent idle.
    pub(super) fn population(&self) -> Result<u64> {
        let work = self.messages + u64::try_from(self.fleets.len())?;
        let hosts = u64::try_from(self.runners.len())?;
        Ok(work.min(hosts.saturating_mul(u64::from(WORKERS))))
    }
}

/// Seed the saturation population and the platform rows its creates resolve,
/// sealing the platform credential under `kek`.
///
/// # Errors
///
/// Whatever Postgres or the create path refused, and a
/// platform default another run already holds.
pub(super) async fn stage(
    stores: &Datastores,
    creations: &Creations,
    kek: &Arc<Kek>,
    prefix: &RunPrefix,
    parameters: Parameters,
    ledger: &mut FixtureLedger,
) -> Result<Staged> {
    let tag = prefix.name(TAG_SUFFIX);
    let mut staged = Staged {
        tenants: Vec::new(),
        fleets: Vec::new(),
        messages: 0,
        runners: Vec::new(),
    };
    for index in 0..TENANTS {
        let tenant = seed::identities(INDEX_BASE + index)?;
        seed::rows(&stores.database, prefix, &tenant, &tag, SEEDED_AT).await?;
        ledger.created(ROWS_PER_CHAT_TENANT);
        owner(stores, &tenant, index).await?;
        staged.tenants.push(tenant);
    }
    platform::stage(stores, kek, INDEX_BASE).await?;
    for (index, tenant) in (0..TENANTS).zip(&staged.tenants) {
        staged.messages += queue(creations, tenant, index).await?;
    }
    for index in 0..parameters.fleets {
        let fleet = seed::identities(INDEX_BASE + TENANTS + index)?;
        seed::rows(&stores.database, prefix, &fleet, &tag, SEEDED_AT).await?;
        fund(stores, &fleet).await?;
        seed::enqueue(&stores.database, &stores.bus, &fleet, TurnKind::Chat).await?;
        ledger.created(ROWS_PER_FLEET);
        staged.fleets.push(fleet);
    }
    for index in 0..parameters.runners {
        let host = prefix.name(&format!("{HOST_SUFFIX}-{index}"));
        let runner =
            seed::runner_identity(&stores.database, &host, &tag, WORKERS, SEEDED_AT).await?;
        staged.runners.push(runner);
        ledger.created(ROWS_PER_RUNNER);
    }
    Ok(staged)
}

/// The chat tenant's owner, whose subject the fleets are created under, and
/// its wallet.
async fn owner(stores: &Datastores, tenant: &SeededFleet, index: u64) -> Result<()> {
    let user = subject(index)?;
    let mut connection = stores.database.acquire().await?;
    UserSeed::new(&user, &tenant.tenant, user.as_str(), user.as_str())
        .insert(&mut *connection)
        .await
        .map_err(seed_refused)?;
    drop(connection);
    fund(stores, tenant).await
}

/// Give a tenant a deep wallet.
async fn fund(stores: &Datastores, tenant: &SeededFleet) -> Result<()> {
    let mut connection = stores.database.acquire().await?;
    WalletSeed::new(&tenant.tenant, DEEP_POOL_NANOS)
        .at(SEEDED_AT)
        .insert(&mut *connection)
        .await
        .map_err(seed_refused)
}

/// Start [`CHATS_PER_TENANT`] fleets for one chat tenant with a first
/// message each, through the route's own create verb, answering how many
/// were queued.
async fn queue(creations: &Creations, tenant: &SeededFleet, index: u64) -> Result<u64> {
    let workspace = tenant.workspace.clone();
    let user = subject(index)?.to_string();
    let access = Access {
        workspace: &workspace,
        subject: &user,
    };
    for _ in 0..CHATS_PER_TENANT {
        let now = clock::now();
        let request = CreateFleetRequest {
            message: MESSAGE.to_owned(),
            operation_id: Entropy::new().uuid7(now)?.to_string(),
            model_ref: Some(PLATFORM_MODEL_REF.to_owned()),
            name: None,
        };
        let request = garde::Unvalidated::new(request)
            .validate()
            .map_err(|report| create_faulted(report.into()))?;
        creations
            .create(access, &request, now)
            .await
            .map_err(create_faulted)?;
    }
    Ok(CHATS_PER_TENANT)
}

/// The owner's id, which is also the subject and address it signs in with.
fn subject(index: u64) -> Result<Uuid7> {
    seed::identifier(KIND_USER, INDEX_BASE + index)
}
