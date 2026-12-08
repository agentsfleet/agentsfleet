//! The real fleet issuer counts live runs, never idle parks, and rolls a park's
//! transfer back on refusal.

use crate::{queue, requests::placement_tag, seed, support::Fixtures};
use af_core::id::Uuid7;
use afd_fleet::run::envelope::HeadKind;
use afd_fleet::run::issue::Census;
use afd_fleet::run::{Acquired, Billed, Issued, Refused, Runs};

type Checked<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Case {
    fixtures: Fixtures,
    runs: Runs,
    runner: Uuid7,
    tenant: Uuid7,
    warm: Uuid7,
    cold: Acquired,
}

impl Case {
    async fn new() -> Checked<Self> {
        let fixtures = Fixtures::create().await;
        let seeded = seed::seeded::<1>(&fixtures).await;
        let [runner] = seeded.runners;
        let runs = fixtures.runs();
        let mut connection = fixtures.database.acquire().await?;
        sqlx::query("UPDATE runner.runners SET worker_count=2 WHERE id=$1")
            .bind(&runner)
            .execute(&mut *connection)
            .await?;
        let active = required(seed::select_fleet(&runs, &runner, &seeded.fleet).await)?;
        let billed = Billed {
            tenant_id: &seeded.tenant,
            posture: seed::POSTURE,
            provider: seed::PROVIDER,
            model: seed::MODEL,
        };
        required(
            runs.issue(&runner, &active, billed, fixtures.enrolled_at())
                .await?
                .ok(),
        )?;
        let warm = extra_fleet(&fixtures, &active, &seeded.tenant).await;
        let cold_fleet = extra_fleet(&fixtures, &active, &seeded.tenant).await;
        let cold = required(seed::select_fleet(&runs, &runner, &cold_fleet).await)?;
        sqlx::query("INSERT INTO thread.threads
            (id,fleet_id,last_runner_id,fencing_token,run_expires_at,created_at,updated_at)
            VALUES ($1,$1,$2,1,clock_timestamp(),now(),now())
            ON CONFLICT (id) DO UPDATE SET last_runner_id=EXCLUDED.last_runner_id,
                fencing_token=EXCLUDED.fencing_token, run_expires_at=EXCLUDED.run_expires_at")
            .bind(&warm).bind(&runner).execute(&mut *connection).await?;
        sqlx::query("INSERT INTO runner.parks
            (lane_id,runner_id,expires_at,created_at,updated_at)
            VALUES ($1,$2,clock_timestamp()+interval '60 seconds',now(),now())
            ON CONFLICT (lane_id) DO UPDATE SET runner_id=EXCLUDED.runner_id,
                expires_at=EXCLUDED.expires_at, updated_at=EXCLUDED.updated_at")
            .bind(&warm).bind(&runner).execute(&mut *connection).await?;
        drop(connection);
        Ok(Self {
            fixtures,
            runs,
            runner,
            tenant: seeded.tenant,
            warm,
            cold,
        })
    }

    async fn issue(&self, acquired: &Acquired) -> Checked<Result<Issued, Refused>> {
        Ok(self
            .runs
            .issue(
                &self.runner,
                acquired,
                Billed {
                    tenant_id: &self.tenant,
                    posture: seed::POSTURE,
                    provider: seed::PROVIDER,
                    model: seed::MODEL,
                },
                self.fixtures.enrolled_at(),
            )
            .await?)
    }

    async fn stamp(&self) -> Checked<Stamp> {
        let mut connection = self.fixtures.database.acquire().await?;
        Ok(sqlx::query_as("SELECT p.expires_at AS park_expires_at,
            (SELECT count(*) FROM thread.runs l WHERE l.runner_id=$1 AND l.status='active') AS active,
            (SELECT count(*) FROM runner.history e WHERE e.runner_id=$1) AS events,
            r.run_version AS choice
            FROM thread.threads s
            LEFT JOIN runner.parks p ON p.lane_id = s.id
            JOIN runner.runners r ON r.id=$1 WHERE s.fleet_id=$2")
            .bind(&self.runner).bind(&self.warm).fetch_one(&mut *connection).await?)
    }
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct Stamp {
    park_expires_at: Option<jiff_sqlx::Timestamp>,
    active: i64,
    events: i64,
    choice: i64,
}

fn required<T>(value: Option<T>) -> Checked<T> {
    value.ok_or_else(|| "complete issue-capacity fixture".into())
}

async fn extra_fleet(fixtures: &Fixtures, active: &Acquired, tenant: &Uuid7) -> Uuid7 {
    let fleet = afd_db::test_util::mint_id();
    fixtures
        .seed_fleet(
            &fleet,
            &active.workspace_id,
            tenant,
            &placement_tag(&active.fleet_id),
        )
        .await;
    queue::enqueue(
        &fixtures.database,
        &fleet,
        &active.workspace_id,
        seed::ACTOR,
        seed::EVENT_TYPE,
        seed::REQUEST_JSON,
        fixtures.enrolled_at(),
    )
    .await;
    fleet
}

#[tokio::test]
async fn the_fleet_issuer_refuses_a_third_worker_and_transfers_its_own_park_once() -> Checked {
    let case = Case::new().await?;
    let before = case.stamp().await?;
    assert_eq!(before.active, 1);
    assert!(before.park_expires_at.is_some());
    let warm = required(seed::select_fleet(&case.runs, &case.runner, &case.warm).await)?;
    assert!(warm.resume_park);
    required(case.issue(&warm).await?.ok())?;
    let after = case.stamp().await?;
    assert!(after.park_expires_at.is_none());
    assert_eq!(after.active, 2);
    assert_eq!(
        after.events, before.events,
        "runs do not append to runner.history"
    );
    assert_eq!(after.choice, before.choice + 1);
    assert_eq!(
        case.issue(&case.cold).await?.err(),
        Some(Refused::CensusFull(Census {
            occupied: 2,
            parked: 0,
            worker_count: 2,
        }))
    );
    assert_eq!(case.stamp().await?, after);
    case.fixtures.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn a_failed_durable_task_source_attach_restores_the_exact_idle_park_and_issue_tallies()
-> Checked {
    let case = Case::new().await?;
    let mut warm = required(seed::select_fleet(&case.runs, &case.runner, &case.warm).await)?;
    // The head as an assignment reads a task's turn; a plain one reads no task
    // source, so only a task's turn can be refused at the attach.
    warm.opened.head = HeadKind::DurableTask;
    let before = case.stamp().await?;
    let mut connection = case.fixtures.database.acquire().await?;
    // Deleting a task clears its foreign key while retaining its assigned generation.
    sqlx::query("UPDATE thread.turns SET durable_task_generation=1 WHERE id=$1")
        .bind(&warm.turn_id)
        .execute(&mut *connection)
        .await?;
    assert_eq!(case.issue(&warm).await?.err(), Some(Refused::Task));
    assert_eq!(
        case.stamp().await?,
        before,
        "attach refusal rolls back the consumed park, run and choice"
    );
    sqlx::query("UPDATE thread.turns SET durable_task_generation=NULL WHERE id=$1")
        .bind(&warm.turn_id)
        .execute(&mut *connection)
        .await?;
    required(case.issue(&warm).await?.ok())?;
    let after = case.stamp().await?;
    assert!(after.park_expires_at.is_none());
    assert_eq!(after.active, 2);
    assert_eq!(
        after.events, before.events,
        "runs do not append to runner.history"
    );
    assert_eq!(after.choice, before.choice + 1);
    drop(connection);
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a park the runner dropped when a run started, which the
// daemon still records for one beat, refuses no free worker; fails_when=the
// issue's census counts idle parks again; seam=the fenced insert's census over
// live Postgres, after a beat that leaves the dropped park recorded.
#[tokio::test]
async fn a_park_the_runner_evicted_does_not_refuse_its_free_worker() -> Checked {
    let case = Case::new().await?;
    // The beat lists no park, and the reconcile keeps the warm fleet's park a
    // beat longer, as it keeps any park written inside the heartbeat interval.
    seed::reports_capable(&case.fixtures, &case.runner).await;
    let before = case.stamp().await?;
    assert_eq!((before.active, before.park_expires_at.is_some()), (1, true));

    let issued = case.issue(&case.cold).await?;

    assert!(issued.is_ok(), "the free worker was refused: {issued:?}");
    assert_eq!(case.stamp().await?.active, 2);
    case.fixtures.cleanup().await;
    Ok(())
}
