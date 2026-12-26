//! Which of a fleet's facts the extraction model reads beside a turn: every one
//! of them, the related ones first, until its request is full.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use af_secrets::Scrub;
use afd_db::test_util::mint_id;
use afd_memory::backend::{MemoryBackend as _, MemoryScope, ScrubbedTurn};

use crate::provider::date_facts;
use crate::test_integration_hybrid::{StubState, hybrid_backend, start_stub};
use crate::workspace::{Grants, Workspace};

/// How long one call to the loopback provider may take.
const WAIT: Duration = Duration::from_secs(5);
/// The most one extraction request may hold: the default model's input window,
/// at one byte a token.
const REQUEST_MAX_BYTES: usize = 272_000;

fn scope_of(ws: &Workspace, fleet: &Uuid7) -> MemoryScope {
    MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    }
}

fn turn(user: &str) -> ScrubbedTurn {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    ScrubbedTurn::scrub(mint_id(), &scrub, user.to_owned(), "Noted.".into(), false)
}

/// Gives `fleet` `count` facts about nothing in particular, each `padding`
/// bytes longer than its own words, all newer than what it holds.
async fn seed_fillers(ws: &Workspace, fleet: &Uuid7, (count, padding): (i32, i32)) {
    let mut connection = ws.database.acquire().await.expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("begin");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("the memory role");
    let ids: Vec<Uuid7> = (0..count).map(|_| mint_id()).collect();
    sqlx::query(
        "INSERT INTO memory.entries \
             (id, fleet_id, workspace_id, key, content, category, workspace_visible, \
              embedding, content_hash, tsv, created_at, updated_at) \
         SELECT filler.id, $2, $3, 'fact:' || filler.at, words.content, 'semantic', FALSE, \
                array_fill(0.01::real, ARRAY[1536])::public.vector, 'hash-' || filler.at, \
                to_tsvector('simple', words.content), now(), now() + make_interval(secs => filler.at) \
           FROM unnest($1::uuid[]) WITH ORDINALITY AS filler (id, at) \
          CROSS JOIN LATERAL (SELECT 'Filler ' || filler.at || ' on printers' || repeat('.', $4) \
                                     AS content) AS words",
    )
    .bind(&ids)
    .bind(fleet)
    .bind(&ws.id)
    .bind(padding)
    .execute(&mut *tx)
    .await
    .expect("the fillers");
    tx.commit().await.expect("commit");
}

/// The numbered facts of the newest prompt the model was sent, and its length.
async fn last_offer(state: &StubState) -> (Vec<String>, usize) {
    let prompts = state.seen_chat_prompts.lock().await;
    let prompt = prompts.last().expect("a prompt was sent");
    let facts = prompt
        .split_once("<existing_memories>\n")
        .and_then(|(_before, rest)| rest.split_once("</existing_memories>"))
        .map(|(facts, _after)| facts.lines().map(str::to_owned).collect())
        .expect("the prompt lists the facts");
    (facts, prompt.len())
}

// Value: protects=a fleet with many facts corrects the one a turn contradicts
// instead of keeping both; fails_when=a fact past some count is left out of the
// prompt, or a related one does not come first; seam=the prompt the model is
// sent and the facts Postgres holds afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_every_fact_is_offered_and_the_related_one_first() {
    let (base_url, state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("many-facts", Grants::default()).await;
    let backend = hybrid_backend(&ws, base_url);
    let scope = scope_of(&ws, &fleet);
    backend
        .ingest_turn(&scope, &turn("Staging runs in eu-west."), WAIT)
        .await
        .expect("the first fact");
    // The model may not change a fact newer than the turn it reads.
    date_facts(&ws.database, &fleet, jiff::Timestamp::UNIX_EPOCH).await;
    seed_fillers(&ws, &fleet, (300, 0)).await;

    backend
        .ingest_turn(&scope, &turn("staging moved to us-east"), WAIT)
        .await
        .expect("the correction");

    let (offered, _length) = last_offer(&state).await;
    assert_eq!(offered.len(), 301, "every fact the fleet holds");
    assert_eq!(
        offered.first().map(String::as_str),
        Some("0: Staging runs in eu-west.")
    );
    let hits = backend
        .search(&scope, "staging region", 10, WAIT)
        .await
        .expect("a search");
    let staging: Vec<&str> = hits
        .iter()
        .map(|hit| hit.content.as_str())
        .filter(|content| content.contains("Staging"))
        .collect();
    assert_eq!(staging, ["Staging runs in us-east."]);
    ws.cleanup().await;
}

// Value: protects=a fleet that holds more than one request can carry still has
// its turns saved; fails_when=the facts overfill the request, which the provider
// refuses for good, or one long fact hides every other; seam=the prompt built
// from Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_more_facts_than_a_request_holds_fill_it_and_no_more() {
    let (base_url, state, _handle) = start_stub().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("long-facts", Grants::default()).await;
    let backend = hybrid_backend(&ws, base_url);
    seed_fillers(&ws, &fleet, (41, 10_000)).await;
    // The newest fact alone is longer than any request.
    lengthen(&ws, &fleet, ("fact:41", 300_000)).await;

    backend
        .ingest_turn(&scope_of(&ws, &fleet), &turn("Nothing new today."), WAIT)
        .await
        .expect("the turn is read");

    let (offered, length) = last_offer(&state).await;
    assert_eq!(offered.len(), 26, "ten kilobytes each, newest first");
    assert!(
        offered
            .first()
            .is_some_and(|fact| fact.contains("Filler 40 on printers"))
    );
    assert!(length <= REQUEST_MAX_BYTES, "{length} bytes");
    ws.cleanup().await;
}

/// Makes the fact under `key` `bytes` long.
async fn lengthen(ws: &Workspace, fleet: &Uuid7, (key, bytes): (&str, i32)) {
    let mut connection = ws.database.acquire().await.expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("begin");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("the memory role");
    let changed = sqlx::query(
        "UPDATE memory.entries SET content = repeat('y', $3) WHERE fleet_id = $1 AND key = $2",
    )
    .bind(fleet)
    .bind(key)
    .bind(bytes)
    .execute(&mut *tx)
    .await
    .expect("the long fact");
    assert_eq!(changed.rows_affected(), 1);
    tx.commit().await.expect("commit");
}
