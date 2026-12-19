//! Run and durable-task plane builders assembled by `construction`.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_approval::IntegrationGrants;
use afd_billing::Accounts;
use afd_credential::provider::Providers;
use afd_fleet::run::history::Conversations;
use afd_fleet::run::{RunService, Runs};
use afd_memory::Memories;
use afd_turns::Turns;
use afd_vault::Vault;

/// What seals stored state: the vault's master key and checkpoint cipher.
pub(super) struct Sealing {
    pub(super) kek: Arc<af_crypto::secret::Kek>,
    pub(super) cipher: af_wire::durable_task::CheckpointCipher,
}

/// The plane every runner verb acts through: runs, gates, grants, wallets,
/// memory, provider keys, the chat thread and declared credentials.
///
/// Takes the pool and the key by value, so [`super::ServingPlane::new`]
/// builds it after every other group has cloned what it needs.
pub(super) fn run_plane(
    database: afd_db::Db,
    Sealing { kek, cipher }: Sealing,
    providers: Providers,
    bus: afd_bus::Handle,
    broker: Arc<afd_credential::credential::Broker>,
    biller: Arc<dyn afd_billing::biller::Biller>,
    notices: afd_turns::view::activity::Notices,
) -> RunService {
    let vault = Vault::new(database.clone(), kek, Entropy::new());
    // Built once: every checkpoint path shares these keys, and this is where a
    // deployment that seals nothing says so.
    let keys = afd_fleet::durable_task::storage::CheckpointKeys::new(
        database.clone(),
        vault.clone(),
        cipher,
    )
    .with_bus(bus.clone());
    RunService {
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(keys),
        runs: Runs::new(database.clone(), bus.clone(), Entropy::new()),
        // The same surface the activity group's `grants` holds, over the same table.
        grants: IntegrationGrants::new(database.clone(), Entropy::new()),
        accounts: Accounts::new(database.clone()),
        biller,
        memories: Memories::new(database.clone(), Entropy::new())
            .with_activity_notices(notices)
            .with_bus(bus),
        providers,
        thread: Arc::new(Conversations::new(database)),
        vault,
        broker,
    }
}

/// One native task owner attaches reporting to the existing run plane.
pub(super) fn durable_task_plane(
    runs: &mut RunService,
    turns: Turns,
    admin_workspace: Option<Uuid7>,
    storage_config: Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>,
    client: reqwest::Client,
    policy: afd_fleet::durable_task::policy::DurableTaskPolicy,
) -> (
    afd_fleet::durable_task::DurableTasks,
    Option<Arc<afd_fleet::durable_task::storage::R2CheckpointStore>>,
) {
    use afd_fleet::durable_task::{
        DurableTaskDependencies, DurableTasks, Github, storage::R2CheckpointStore,
    };
    let keys = runs.turn_checkpoints.keys().clone();
    let storage = storage_config
        .zip(admin_workspace.clone())
        .map(|(cfg, admin)| Arc::new(R2CheckpointStore::new(cfg, admin, keys, client.clone())));
    runs.turn_checkpoints = runs
        .turn_checkpoints
        .clone()
        .with_storage(storage.as_deref().cloned());
    let deps = DurableTaskDependencies {
        policy,
        admin_workspace,
        storage: storage.as_deref().cloned(),
        github: Some(Github::new(runs.clone(), client)),
        ..DurableTaskDependencies::from(&*runs)
    };
    let tasks = DurableTasks::new(runs.runs.clone(), turns, deps);
    runs.durable_task_reports = Some(Arc::new(tasks.clone()));
    (tasks, storage)
}
