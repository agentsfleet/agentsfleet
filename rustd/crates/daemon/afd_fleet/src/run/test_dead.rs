//! A run plane over datastores nobody answers on, for the unit tests that
//! prove what each failure arm does.
//!
//! Every handle is lazy and opens no socket until asked, so a test gets the
//! refusal a real outage produces without a datastore anywhere near it.

#![expect(
    clippy::expect_used,
    reason = "a fixture whose own constants are malformed should stop the suite"
)]

use std::sync::Arc;

use af_core::id::{ENTROPY_LEN, Uuid7};
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_billing::Accounts;
use afd_credential::credential::platform::Platform;
use afd_credential::credential::{Broker, Vendors};
use afd_credential::provider::Providers;
use afd_credential::secrets::Registry;
use afd_db::Db;
use afd_vault::Vault;
use jiff::Timestamp;

use crate::run::affinity::Fence;
use crate::run::envelope::{Acquired, Kind};
use crate::run::pull::RunService;
use crate::run::store::Runs;
use afd_memory::Memories;

/// The instant every fixture here is stamped at.
pub(crate) const AT: Timestamp = Timestamp::constant(1_767_225_600, 0);

/// A pool whose every acquire fails as the transport class.
pub(crate) fn database() -> Db {
    afd_db::test_util::unreachable_db()
}

/// A bus whose every publish and subscribe fails.
pub(crate) fn bus() -> afd_bus::Handle {
    afd_bus::test_util::unreachable()
}

/// A run store over both.
pub(crate) fn runs() -> Runs {
    Runs::new(database(), bus(), Entropy::new())
}

/// The whole run plane over both.
#[expect(
    clippy::disallowed_methods,
    reason = "the broker's vendors hold Platform::empty(), so this client never exchanges a credential or sends a request; afd_identity::direct's deadline and no_proxy have nothing to bound"
)]
pub(crate) fn plane() -> RunService {
    let kek = Arc::new(Kek::from_bytes([7; af_crypto::KEY_LEN]));
    RunService {
        durable_task_reports: None,
        turn_checkpoints: crate::run::turn_checkpoint::TurnCheckpoints::new(
            crate::durable_task::storage::CheckpointKeys::over(
                database(),
                Arc::clone(&kek),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        runs: runs(),
        accounts: Accounts::new(database()),
        biller: Arc::new(biller()),
        memories: Memories::new(database(), Entropy::new()),
        providers: Providers::new(database(), Arc::clone(&kek), Entropy::new()),
        vault: Vault::new(database(), kek, Entropy::new()),
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::new(Vendors::new(
                database(),
                Platform::empty(),
                reqwest::Client::new(),
            )),
        )),
        restrictions: afd_approval::AccessRestrictions::new(database(), Entropy::new()),
        thread: Arc::new(crate::run::history::Conversations::new(database())),
    }
}

/// The built-in biller over the dead pool.
pub(crate) fn biller() -> afd_billing::ledger::LedgerBiller {
    afd_billing::ledger::LedgerBiller::new(database())
}

/// A fixed identifier, distinct per `seed`.
pub(crate) fn id(seed: u8) -> Uuid7 {
    Uuid7::encode(AT, [seed; ENTROPY_LEN]).expect("a fixed instant encodes")
}

/// An assigned fresh event on the active fleet `id(1)`, as a poll would have
/// handed it.
pub(crate) fn acquired() -> Acquired {
    Acquired {
        addressed: false,
        predecessor_run_id: None,
        lane_id: id(1),
        lane_type: af_core::lane::lane_type::CHAT.to_owned(),
        parent_lane_id: None,
        role_name: None,
        model_override: None,
        workspace_mode: None,
        subagent_spec: None,
        fleet_id: id(1),
        durable_task_id: None,
        fence: Fence::from_i64(3),
        held_until: af_core::clock::after(AT, afd_runner::timing::RUN_TTL),
        kind: Kind::Fresh,
        turn_id: id(5),
        actor: "fixture:steer".to_owned(),
        event_type: "chat".to_owned(),
        request_json: "{}".to_owned(),
        workspace_id: id(2),
        turn_created_at: AT,
        resume_park: false,
        redelivered: false,
        earlier_runs: 0,
        opened: crate::run::envelope::Opened::unread(id(2), id(3)),
    }
}
