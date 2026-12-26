//! Integration coverage for `PgHybridBackend::search` empty, zero-limit, and
//! degraded key-lookup guard paths.
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "integration test builds bounded client for hybrid search guard paths"
)]

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use afd_memory::backend::hybrid::{
    DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig, HybridKeySource, KeyLookup,
    PgHybridBackend,
};
use afd_memory::backend::{MemoryBackend, MemoryScope};

use crate::workspace::{Grants, Workspace};

#[derive(Debug)]
struct FixedKeySource(Option<&'static str>);

#[async_trait::async_trait]
impl HybridKeySource for FixedKeySource {
    async fn api_key(&self) -> KeyLookup {
        self.0.map_or(KeyLookup::Unconfigured, |reason| {
            KeyLookup::Failed(reason.to_owned())
        })
    }
}

fn build_backend(database: afd_db::Db, failure: Option<&'static str>) -> PgHybridBackend {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("http client");
    PgHybridBackend::new(
        database,
        Entropy::new(),
        client,
        HybridConfig {
            openai_base_url: "http://127.0.0.1:1".to_owned(),
            llm_model: DEFAULT_LLM_MODEL.to_owned(),
            embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        },
        Arc::new(FixedKeySource(failure)),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_hybrid_search_guards_empty_zero_limit_and_degraded_keys() {
    let ws = Workspace::create().await;
    let fleet = ws.fleet("hybrid-search-guards", Grants::default()).await;
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet,
        include_shared: false,
    };
    let timeout = Duration::from_secs(5);
    let failed = build_backend(ws.database.clone(), Some("temporary vault outage"));
    assert_eq!(
        failed
            .search(&scope, "   ", 5, timeout)
            .await
            .expect("empty query")
            .len(),
        0
    );
    assert_eq!(
        failed
            .search(&scope, "eu-west", 0, timeout)
            .await
            .expect("zero limit")
            .len(),
        0
    );
    assert_eq!(
        failed
            .search(&scope, "eu-west", 5, timeout)
            .await
            .expect("degraded FTS on key failure")
            .len(),
        0
    );
    let unconfigured = build_backend(ws.database.clone(), None);
    assert_eq!(
        unconfigured
            .search(&scope, "eu-west", 5, timeout)
            .await
            .expect("degraded FTS when unconfigured")
            .len(),
        0
    );
    ws.cleanup().await;
}
