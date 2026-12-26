//! A refused funding leaves no call, no payload and no debit; once the payer is funded the
//! same request issues.

use af_core::{error_code, id::Uuid7, test_util::trace::Capture};
use af_wire::durable_task::{DecisionCallState, DecisionReservationInput};
use afd_billing::{
    Nanos,
    biller::{Account, Ask, Balance, Biller, Funds},
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRun, DurableTasks};
use serde_json::{Value, json};

use super::{
    super::fixture::{Case, exercise},
    fixture::{Decisions, known, request},
};

#[derive(Clone, Copy)]
enum Funding {
    Short,
    Debt,
}

#[tokio::test]
async fn a_refused_funding_leaves_no_call() {
    for funding in [Funding::Short, Funding::Debt] {
        exercise(async |case| refused(case, funding).await).await;
    }
}

/// A wallet the first copy of a request empties while the second is checked.
#[derive(Debug)]
struct EmptiedByTheFirst {
    tasks: DurableTasks,
    runner: Uuid7,
    run: Uuid7,
    fence: u64,
    input: garde::Valid<DecisionReservationInput>,
}

#[async_trait::async_trait]
impl Biller for EmptiedByTheFirst {
    async fn check(&self, ask: &Ask) -> afd_billing::Result<Funds> {
        let run = DurableTaskRun {
            runner_id: &self.runner,
            run_id: &self.run,
            fencing_token: self.fence,
        };
        let first = self.tasks.reserve_decision(run, &self.input).await;
        assert!(first.expect("the first copy is sent").into_parts().0);
        Ok(Funds::Short {
            available: Nanos::ZERO,
            asked: ask.next,
        })
    }

    async fn balance(&self, _payer: &Account) -> afd_billing::Result<Balance> {
        Ok(Balance {
            balance: Nanos::ZERO,
            exhausted_at: None,
        })
    }
}

// Value: protects=a second copy of a request already sent is answered with that
// request, whatever is left in the wallet; fails_when=an empty wallet skips the
// search and the task reads "add credit"; seam=two copies of one reservation,
// the first sent between the second's lookups and its wallet check.
#[tokio::test]
async fn integration_a_second_copy_of_a_sent_request_is_not_refused_for_credit() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let input = fixture.call_input().await;
        let first = garde::Unvalidated::new((*input).clone())
            .validate()
            .expect("the same request");
        let run = case.run();
        let mut dependencies = fixture.dependencies.clone();
        dependencies.biller = std::sync::Arc::new(EmptiedByTheFirst {
            tasks: fixture.tasks.clone(),
            runner: run.runner_id.clone(),
            run: run.run_id.clone(),
            fence: run.fencing_token,
            input: first,
        });
        let (runs, turns) = (case.held.runs.clone(), case.turns.clone());
        let second = DurableTasks::new(runs, turns, dependencies);

        let answered = second.reserve_decision(run, &input).await;

        let (issued, _saved) = answered.expect("the saved call answers").into_parts();
        assert!(!issued, "nothing is sent twice");
        assert_eq!(fixture.counts().await, (1, 1, 0));
        fixture.model.finish().await.expect("fixture cleanup");
    })
    .await;
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn refused(case: &Case, funding: Funding) {
    let capture = Capture::install();
    let fixture = Decisions::create(case).await;
    let balance = case
        .held
        .fixtures
        .balance(&case.held.tenant)
        .await
        .expect("funded owner");
    let remaining = match funding {
        Funding::Short => 0,
        Funding::Debt => -1,
    };
    case.held
        .fixtures
        .seed_wallet(&case.held.tenant, remaining)
        .await;
    let reason = "insufficient_credit";
    refuse_twice(&fixture).await;
    funding_events(&capture, case, reason);
    recover(&fixture, balance).await;
    fixture
        .model
        .finish()
        .await
        .expect("decision model fixture lifecycle");
}

async fn refuse_twice(fixture: &Decisions<'_>) {
    let case = fixture.case;
    let financial = wallet_snapshot(fixture).await;
    for _ in 0..2 {
        let input = fixture.call_input().await;
        let failure = fixture
            .tasks
            .reserve_decision(case.run(), &input)
            .await
            .expect_err("native funding refusal cannot issue provider material");
        assert_eq!(failure.code(), error_code::RUN_RENEWAL_NO_CREDITS);
        assert_eq!(fixture.counts().await, (0, 0, 0), "a refusal saves nothing");
        assert_eq!(wallet_snapshot(fixture).await, financial);
    }
}

fn funding_events(capture: &Capture, case: &Case, reason: &'static str) {
    let events = capture.events();
    let refusals = events
        .iter()
        .filter(|event| event.field("event") == Some("dt_decision_funding_refused"))
        .map(|event| (event.field("reason"), event.field("run_id")))
        .collect::<Vec<_>>();
    assert_eq!(
        refusals,
        [(Some(reason), Some(case.run().run_id.as_str())); 2]
    );
}

async fn recover(fixture: &Decisions<'_>, balance: i64) {
    let case = fixture.case;
    case.held
        .fixtures
        .seed_wallet(&case.held.tenant, balance)
        .await;
    let input = fixture.call_input().await;
    let (issued, body) = fixture.reserve(&input).await;
    assert!(issued);
    assert_eq!(fixture.counts().await, (1, 1, 0));
    let request = request(&body);
    let receipt = known(&request);
    let recorded = fixture.record(&request.call_id, receipt.clone()).await;
    assert_eq!(
        (recorded.state, recorded.charged_nanos.as_deref()),
        (DecisionCallState::Known, Some("3"))
    );
    let mut replay = recorded;
    replay.replayed = true;
    assert_eq!(fixture.record(&request.call_id, receipt).await, replay);
    assert_eq!(fixture.counts().await, (1, 1, 1));
    // The known receipt's line debits the wallet once atomically on insert.
    assert_eq!(
        case.held.fixtures.balance(&case.held.tenant).await,
        Some(balance - 3)
    );
    let (issued, response) = fixture.reserve(&input).await;
    assert!(!issued);
    assert_eq!(
        response.pointer("/recorded/disposition"),
        Some(&json!("current"))
    );
    assert_eq!(fixture.counts().await, (1, 1, 1));
}

async fn wallet_snapshot(fixture: &Decisions<'_>) -> (Value, Value) {
    sqlx::query_as("SELECT to_jsonb(w),COALESCE((SELECT jsonb_agg(to_jsonb(u) ORDER BY u.seq) FROM billing.usage_events u WHERE u.run_id=$2),'[]'::jsonb) FROM billing.wallets w WHERE w.tenant_id=$1")
        .bind(&fixture.case.held.tenant).bind(&fixture.case.held.run_key)
        .fetch_one(&mut *fixture.case.held.fixtures.database.acquire().await.expect("native financial observer"))
        .await.expect("entire wallet and original usage ledger")
}
