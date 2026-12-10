//! One GitHub write grant, two runs: an ordinary run gets draft-PR write
//! egress rules and mints a write token, while a durable task run on the same
//! grant gets neither and mints a read-only token.

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use af_fleet_runtime::config::Access;
use afd_credential::credential::{Ask, Broker, Exchanger, Minted, Outcome};
use afd_credential::secrets::connector::{Connector, Registry};
use afd_fleet::run::Verdict;
use zeroize::Zeroizing;

use super::access::Live;
use super::access_consent::{
    approve_linkwarden_and_wait, bind_task_from_resumed_run, deliver_next, priya_with_tasks,
    report_delivered, run_identity,
};
use super::*;
use crate::grants::GITHUB;

// Value: protects=on one GitHub write grant, an ordinary run gets draft-PR
// write egress rules and mints a write token, while a durable task run on the
// same grant gets no write egress rules and mints a read-only runner token;
// fails_when=deliver and mint disagree on durable-task narrowing;
// seam=delivery + RunService::mint + DurableTasks::interpret over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn write_grant_mints_read_only_token_and_read_rules_on_durable_task_run() {
    let fixtures = Fixtures::create().await;
    let live = priya_with_tasks(&fixtures).await;
    approve_linkwarden_and_wait(&fixtures, &live).await;

    let (run2_id, fence2) = assert_ordinary_run_writes(&fixtures, &live).await;
    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run2_id,
        fence2,
        &live.ready.turn_id,
    )
    .await;
    report_delivered(&fixtures, &live.ready, &run2_id, Verdict::Succeeded).await;
    assert_task_run_reads(&fixtures, &live).await;

    fixtures.cleanup().await;
}

/// Delivers the ordinary Run 2 on the write grant, asserts it carries its
/// draft-PR write rules and mints a write token, and returns its identity.
async fn assert_ordinary_run_writes(fixtures: &Fixtures, live: &Live) -> (Uuid7, u64) {
    let (ordinary_turn, run2) = deliver_next(
        fixtures,
        &live.ready,
        "ordinary Run 2 selectable",
        "ordinary Run 2 delivered",
    )
    .await;
    let ordinary_branch = afd_gate::policy::repair::branch_for(ordinary_turn.as_str());
    assert!(
        run2.to_string().contains(&ordinary_branch),
        "ordinary write-bound run must carry its draft-PR write rules ({ordinary_branch})"
    );
    let (run2_id, fence2) = run_identity(&run2);
    assert_eq!(
        mint_github_access(fixtures, &live.ready.runner, &run2_id, fence2).await,
        Access::Write,
        "ordinary run on a write grant mints a write token"
    );
    (run2_id, fence2)
}

/// Delivers the durable task Run 3 on the same grant and asserts it carries
/// no draft-PR write rules and mints a read-only token.
async fn assert_task_run_reads(fixtures: &Fixtures, live: &Live) {
    let (task_turn, run3) = deliver_next(
        fixtures,
        &live.ready,
        "durable task Run 3 selectable",
        "durable task Run 3 delivered",
    )
    .await;
    let task_branch = afd_gate::policy::repair::branch_for(task_turn.as_str());
    assert!(
        !run3.to_string().contains(&task_branch),
        "durable task run must not carry draft-PR write rules ({task_branch})"
    );
    let (run3_id, fence3) = run_identity(&run3);
    assert_eq!(
        mint_github_access(fixtures, &live.ready.runner, &run3_id, fence3).await,
        Access::Read,
        "durable task run on a write grant narrows runner mint to read-only"
    );
}

/// An `Exchanger` that records the access level a GitHub mint asks for and
/// answers with a token worth nothing.
#[derive(Debug, Default)]
struct Record(Mutex<Option<Access>>);

impl Exchanger for Record {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        let access = ask
            .binding
            .map(af_fleet_runtime::config::RepositoryBinding::access);
        *self.0.lock().expect("record lock") = access;
        Box::pin(std::future::ready(Outcome::Ok(Minted {
            token: Zeroizing::new("ghs_recorded".to_owned()),
            expires_at: af_core::clock::after(
                af_core::clock::now(),
                std::time::Duration::from_secs(300),
            ),
            rotated_refresh_token: None,
        })))
    }
}

/// Calls `RunService::mint` for `GITHUB` through a recording `Exchanger`,
/// returning the `Access` level requested from GitHub.
async fn mint_github_access(
    fixtures: &Fixtures,
    runner: &Uuid7,
    run_id: &Uuid7,
    fencing_token: u64,
) -> Access {
    let recorder = Arc::new(Record::default());
    let plane = afd_fleet::run::RunService {
        durable_task_reports: None,
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::clone(&recorder) as Arc<dyn Exchanger>,
        )),
        ..fixtures.plane()
    };
    plane
        .mint(
            runner,
            &crate::requests::mint(run_id.as_str(), fencing_token, GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect("GitHub credential mint succeeds");
    let access = *recorder.0.lock().expect("record lock");
    access.expect("GitHub mint received a repository binding")
}
