//! The report's pricing: the closing cost counts the statement's own lines, its
//! runtime line matches the rater, a report under the wrong pricing facts
//! writes nothing, one settles while prices are published, and a warm replica
//! reads no price book.
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_wire::usage::UsageLine;
use afd_billing::price::{PriceBook, Rater, Window};
use afd_billing::rates::Posture;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window as Counted};
use afd_fleet::run::Committed;
use afd_fleet::run::usage::Pricing;

use crate::report_commit::{RESPONSE_ACCEPTED, report};
use crate::report_seed::{held, held_in};
use crate::seed::{MODEL, PROVIDER};
use crate::support::Fixtures;
use crate::test_integration_report_statement::{reported, runtime_lines};

#[tokio::test]
async fn closing_cost_counts_the_reports_own_lines() {
    const LOGGED: i64 = 500;
    let held = held().await;
    sqlx::query(
        "INSERT INTO billing.usage_events (id, run_id, seq, kind, tenant_id, workspace_id, \
         fleet_id, fleet_name, turn_id, provider, model, posture, requested_at, \
         input_token_count, cached_input_token_count, cache_write_token_count, \
         cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, runtime_ms, \
         unpriced_token_count, charged_nanos, created_at) \
         SELECT uuidv7(), l.id, 7, $3::text, l.tenant_id, l.workspace_id, l.fleet_id, 'Support triage', \
                l.turn_id, l.provider, l.model, l.posture, now(), 0, 0, 0, 0, 0, 0, 0, 0, $2, now() \
         FROM loops.runs l WHERE l.id = $1",
    )
    .bind(&held.issued.run_id)
    .bind(LOGGED)
    .bind(af_wire::usage::LineKind::Model.as_str())
    .execute(&mut *held.fixtures.database.acquire().await.expect("biller"))
    .await
    .expect("an earlier line of the event");
    let before = afd_turns::view::fleet_counters(&held.fixtures.database, &held.fleet)
        .await
        .expect("counters");
    let run = reported(&held).await;
    let at = af_core::clock::after(held.now, crate::report_seed::SLICE);

    let Committed::Settled {
        charged, closed, ..
    } = held
        .runs
        .commit_report(report(
            &held.issued.run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            at,
        ))
        .await
        .expect("the report commits")
    else {
        unreachable!("the run is the runner's and live");
    };

    let closed = closed.expect("the event closed");
    assert!(charged.as_i64() > 0, "the report logged a runtime line");
    assert_eq!(closed.row.cost_nanos, Some(LOGGED + charged.as_i64()));
    assert_eq!(
        closed.counters.budget_used_nanos,
        before.budget_used_nanos + charged.as_i64(),
        "the budget moved by the report's own lines"
    );
    held.fixtures.cleanup().await;
}

// Value: protects=statement pricing equals the rater; fails_when=the runtime
// line's number, charge or tier drifts from what the rater writes;
// why_new=the runtime line is priced inside the statement; seam=none;
// no_claim=the batch and expiry statements, which their own suites price.
#[tokio::test]
async fn statement_lines_match_rater() {
    let held = held().await;
    let run = reported(&held).await;
    let at = af_core::clock::after(held.now, crate::report_seed::SLICE);
    held.runs
        .commit_report(report(
            &held.issued.run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            at,
        ))
        .await
        .expect("the report commits");

    let [(seq, runtime_ms, charged, price)] = runtime_lines(&held)
        .await
        .try_into()
        .expect("one runtime line");
    let book = PriceBook::load(
        &mut *held.fixtures.database.acquire().await.expect("reader"),
        PROVIDER,
        MODEL,
    )
    .await
    .expect("the book reads");
    let line = UsageLine::runtime(
        u32::try_from(seq).expect("a slice start"),
        held.now,
        u32::try_from(runtime_ms).expect("a slice's milliseconds"),
    );
    let rated = Rater::new(
        &book,
        Posture::Platform,
        Window {
            from: run.run_created_at,
            until: af_core::clock::now(),
        },
    )
    .rate(&line)
    .expect("the line rates");
    assert_eq!(seq, 0, "the run's first slice starts with the run");
    assert_eq!(charged, rated.charged.as_i64());
    assert_eq!(price, rated.price);
    held.fixtures.cleanup().await;
}

// Value: protects=a wrong pricing guess writes nothing; fails_when=lines are
// logged against another model; why_new=the statement guards on the facts it
// was priced at; seam=none; no_claim=a guess that names the right model.
#[tokio::test]
async fn report_with_wrong_pricing_facts_writes_nothing() {
    let held = held().await;
    let run = reported(&held).await;
    let wrong = Pricing::load(
        &held.fixtures.database,
        Posture::Platform,
        PROVIDER,
        "another-model",
        held.issued.run_id.as_str(),
    )
    .await;
    let at = af_core::clock::after(held.now, crate::report_seed::SLICE);

    let committed = held
        .runs
        .commit_report(report(
            &held.issued.run_id,
            &held.runner,
            &run,
            (&held.run_key, &wrong),
            RESPONSE_ACCEPTED,
            at,
        ))
        .await
        .expect("the report commits");

    assert!(
        matches!(committed, Committed::Settled { .. }),
        "{committed:?}"
    );
    let models: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT model FROM billing.usage_events WHERE run_id = $1")
            .bind(&held.run_key)
            .fetch_all(&mut *held.fixtures.database.acquire().await.expect("observer"))
            .await
            .expect("models");
    assert_eq!(
        models,
        [MODEL],
        "the retry priced under the run's own model"
    );
    assert_eq!(runtime_lines(&held).await.len(), 1, "settled once");
    held.fixtures.cleanup().await;
}

/// Edits the catalogue again and again, as publishing a price list does once per
/// model, so nearly every price read is stale by the time its statement runs.
const PUBLISH_PRICES: &str = "DO $$ BEGIN FOR edit IN 1..4000 LOOP \
    UPDATE model.revision SET number = number + 1, updated_at = now(); COMMIT; \
    END LOOP; END $$";

/// Whether an edit has landed since the catalogue stood at `$1`.
const PUBLISHING: &str = "SELECT number > $1 FROM model.revision";

// Value: protects=a finished answer outlives a price list being published;
// fails_when=a report is refused because the catalogue moved again under its
// rerun; why_new=the rerun was capped at one; seam=none; no_claim=which edit's
// prices the report lands on.
#[tokio::test]
async fn a_report_settles_while_prices_are_published() {
    let held = held_in(Fixtures::create_isolated().await).await;
    // Only a model with a published price is guarded on the catalogue's version.
    held.fixtures.seed_model_rate(PROVIDER, MODEL).await;
    let pricing = held.fixtures.pricing(&held.issued.run_id).await;
    let run = reported(&held).await;
    let owner = held.fixtures.open(DbRole::Migrator).await;
    let mut operator = owner.acquire().await.expect("operator");
    let mut watch = owner.acquire().await.expect("watcher");
    let before: i64 = sqlx::query_scalar("SELECT number FROM model.revision")
        .fetch_one(&mut *watch)
        .await
        .expect("read the catalogue's version");
    let at = af_core::clock::after(held.now, crate::report_seed::SLICE);

    let (published, committed) = tokio::join!(
        sqlx::raw_sql(PUBLISH_PRICES).execute(&mut *operator),
        async {
            while !sqlx::query_scalar::<_, bool>(PUBLISHING)
                .bind(before)
                .fetch_one(&mut *watch)
                .await
                .expect("read the catalogue's version")
            {}
            held.runs
                .commit_report(report(
                    &held.issued.run_id,
                    &held.runner,
                    &run,
                    (&held.run_key, &pricing),
                    RESPONSE_ACCEPTED,
                    at,
                ))
                .await
        },
    );

    published.expect("the price list is published");
    let committed = committed.expect("the report commits");
    assert!(
        matches!(committed, Committed::Settled { .. }),
        "{committed:?}"
    );
    assert_eq!(runtime_lines(&held).await.len(), 1, "settled once");
    drop((operator, watch));
    owner.close().await;
    held.fixtures.cleanup().await;
}

/// A fragment of the price book read, `afd_billing`'s `select_price_book.sql`.
const PRICE_BOOK_READ: &str = "p.input_nanos_per_mtok";

// Value: protects=a warm replica's report reads no price book; fails_when=the
// report loads its book past the version-keyed cache; why_new=the report's
// book moved into the cache; seam=none; no_claim=a catalogue edit between
// the two, which the statement's version guard and its reprice answer.
#[tokio::test]
async fn a_warm_replica_report_reads_no_price_book() {
    let held = held_in(Fixtures::create_isolated().await).await;
    held.fixtures.seed_model_rate(PROVIDER, MODEL).await;
    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let plane = held.fixtures.plane();
    let request = crate::test_integration_parked_sandbox::report::processed(&held, None);
    let mut untimed = af_observability::verb_span::VerbClock::untimed();

    let cold = Counted::open(&owner).await;
    plane
        .report_with(&held.runner, &request, held.now, None, &mut untimed)
        .await
        .expect("the report settles the run");
    let cold = cold.close().await;
    let warm = Counted::open(&owner).await;
    plane
        .report_with(&held.runner, &request, held.now, None, &mut untimed)
        .await
        .expect("the replay answers the stored outcome");
    let warm = warm.close().await;

    assert_eq!(
        cold.calls_containing(PRICE_BOOK_READ),
        1,
        "{:?}",
        cold.statements()
    );
    assert_eq!(
        warm.calls_containing(PRICE_BOOK_READ),
        0,
        "{:?}",
        warm.statements()
    );
    drop(plane);
    owner.close().await;
    held.fixtures.cleanup().await;
}
