//! A fixture's change to a shared table never holds the lane up: while it waits
//! for the table, the writes that arrive after it still go through.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use afd_db::login::LOCK_TIMEOUT;
use afd_db::test_util::TestDatabase;
use afd_db::test_util::shared_table::change;
use sqlx::{Connection as _, PgConnection};

/// One more row of the table under test.
const WRITE: &str = "INSERT INTO busy VALUES (1)";

async fn connect(url: &str) -> PgConnection {
    let connected = PgConnection::connect(url).await;
    connected.expect("the lane's owner connects")
}

async fn run(connection: &mut PgConnection, statement: &'static str) {
    let ran = sqlx::query(statement).execute(connection).await;
    ran.expect("the statement runs");
}

/// Returns once some session waits for a lock on `busy`.
async fn someone_waits(watcher: &mut PgConnection) {
    let waits = "SELECT EXISTS (SELECT 1 FROM pg_locks \
                 WHERE relation = 'busy'::regclass AND NOT granted)";
    let seen = async {
        loop {
            let waiting: bool = sqlx::query_scalar(waits)
                .fetch_one(&mut *watcher)
                .await
                .expect("the lock table reads");
            if waiting {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let seen = tokio::time::timeout(Duration::from_secs(10), seen).await;
    seen.expect("the change asks for the table");
}

// Value: protects=the shared lane keeps writing while a fixture waits to
// change a table one test holds; fails_when=the change waits in the table's
// queue, so every later write waits behind it until its own lock timeout;
// seam=`shared_table::change` over live Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_waits_for_a_held_table_lets_later_writes_through() {
    let lane = TestDatabase::create().await;
    let (mut holder, mut writer) = (connect(&lane.url()).await, connect(&lane.url()).await);
    run(&mut holder, "CREATE TABLE busy (id int)").await;
    run(&mut holder, "BEGIN").await;
    run(&mut holder, WRITE).await;
    let install = [
        "CREATE FUNCTION pass() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$",
        "CREATE TRIGGER pass BEFORE INSERT ON busy FOR EACH ROW EXECUTE FUNCTION pass()",
    ]
    .map(str::to_owned);
    let url = lane.url();
    let changing = tokio::spawn(async move { change(&url, &install).await });
    someone_waits(&mut writer).await;

    // What the API role allows a statement, so a write that waits longer fails
    // here as it fails in the lane.
    sqlx::query("SELECT set_config('lock_timeout', $1, false)")
        .bind(LOCK_TIMEOUT)
        .execute(&mut writer)
        .await
        .expect("the writer waits as the API role does");
    let written = sqlx::query(WRITE).execute(&mut writer).await;

    assert!(written.is_ok(), "{written:?}");
    assert!(!changing.is_finished(), "the table is still held");
    run(&mut holder, "COMMIT").await;
    let changed = changing.await.expect("the change is not cancelled");
    changed.expect("the change lands once the table is free");
    let triggers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_trigger WHERE tgrelid = 'busy'::regclass")
            .fetch_one(&mut writer)
            .await
            .expect("the triggers count");
    assert_eq!(triggers, 1);
    for connection in [holder, writer] {
        connection.close().await.expect("the connection closes");
    }
    lane.cleanup().await;
}
