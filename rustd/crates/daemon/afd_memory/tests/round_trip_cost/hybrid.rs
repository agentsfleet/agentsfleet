//! Batched role-switch and HNSW GUC cost proofs for [`PgHybridBackend`].

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_secrets::Scrub;
use afd_db::Db;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{Window, transactions_begun};
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, PgHybridBackend, StaticKeySource,
};
use afd_memory::backend::{MemoryBackend as _, MemoryScope, ScrubbedTurn};

use super::{CountedFixture, assert_no_prepared_set_local, prepared_statements};
use crate::test_integration_hybrid::start_stub;

fn build_hybrid(db: Db, base_url: String, with_key: bool) -> PgHybridBackend {
    let key = if with_key {
        StaticKeySource::some(SecretString::new("test-key".to_owned()))
    } else {
        StaticKeySource::none()
    };
    PgHybridBackend::new(
        db,
        Entropy::new(),
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client"),
        HybridConfig {
            openai_base_url: base_url,
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(key),
    )
}

async fn assert_hybrid_search_cost(
    fixture: &CountedFixture,
    read_api: &Db,
    backend: &PgHybridBackend,
    scope: &MemoryScope,
    query: &str,
    expected_hnsw_calls: u64,
) {
    let acq = read_api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    let hits = backend
        .search(scope, query, 5, Duration::from_secs(5))
        .await
        .expect("hybrid search");
    let obs = window.close().await;
    assert!(hits.iter().any(|h| h.content == "Staging runs in eu-west."));
    assert_eq!(read_api.acquires() - acq, 1);
    assert_eq!(transactions_begun(&fixture.owner).await - begun, 1);
    assert_eq!(obs.calls_containing("memory.entries"), 1);
    assert_eq!(
        obs.calls_containing("hnsw.iterative_scan"),
        expected_hnsw_calls
    );
    assert_no_prepared_set_local(&prepared_statements(read_api).await);
}

async fn assert_noop_ingest_cost(
    fixture: &CountedFixture,
    read_api: &Db,
    hybrid: &PgHybridBackend,
    scope: &MemoryScope,
    scrub: &Scrub,
) {
    let noop_turn = ScrubbedTurn::scrub(
        mint_id(),
        scrub,
        "Nothing changed today.".into(),
        "Ack.".into(),
        false,
    );
    let acq = read_api.acquires();
    let begun = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    hybrid
        .ingest_turn(scope, &noop_turn, Duration::from_secs(5))
        .await
        .expect("offered_facts noop ingest");
    let obs = window.close().await;
    assert_eq!(read_api.acquires() - acq, 1);
    assert_eq!(transactions_begun(&fixture.owner).await - begun, 1);
    assert_eq!(obs.calls_containing("memory.entries"), 1);
    assert_eq!(obs.calls_containing("hnsw.iterative_scan"), 1);
    assert_no_prepared_set_local(&prepared_statements(read_api).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_hybrid_batches_begin_role_and_hnsw_guc() {
    let (base_url, _state, _stub) = start_stub().await;
    let fixture = CountedFixture::create().await;
    let scope = MemoryScope {
        workspace_id: fixture.workspace_id.clone(),
        fleet_id: fixture.reader_id.clone(),
        include_shared: false,
    };
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    // Seed one fact through `seed_api` so `read_api` has never prepared `ASSUME_MEMORY_ROLE`.
    let seed_backend = build_hybrid(fixture.seed_api.clone(), base_url.clone(), true);
    let seed_turn = ScrubbedTurn::scrub(
        mint_id(),
        &scrub,
        "Staging runs in eu-west.".into(),
        "Noted.".into(),
        false,
    );
    seed_backend
        .ingest_turn(&scope, &seed_turn, Duration::from_secs(5))
        .await
        .expect("seed fact");

    let read_api = fixture.open_single_api_pool().await;
    let hybrid = build_hybrid(read_api.clone(), base_url.clone(), true);
    let fts_only = build_hybrid(read_api.clone(), base_url, false);

    assert_hybrid_search_cost(&fixture, &read_api, &hybrid, &scope, "staging region", 1).await;
    assert_noop_ingest_cost(&fixture, &read_api, &hybrid, &scope, &scrub).await;
    assert_hybrid_search_cost(&fixture, &read_api, &fts_only, &scope, "staging", 0).await;

    read_api.close().await;
    fixture.cleanup().await;
}
