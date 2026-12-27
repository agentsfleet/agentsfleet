#![expect(
    clippy::expect_used,
    reason = "unit tests assert invariants by panicking"
)]

use af_core::id::Uuid7;
use af_secrets::Scrub;

use super::openai::{self, ExistingFact, ReconcileAction};
use super::prompt;
use super::reconcile::{TURN_QUERY_MAX_BYTES, collect_texts, prepare_mutations, turn_query_text};
use super::store::PreparedMutation;
use crate::backend::ScrubbedTurn;

/// When every fixture turn settled.
const SETTLED: jiff::Timestamp = jiff::Timestamp::UNIX_EPOCH;

#[test]
fn turn_query_text_handles_empty_and_multibyte_truncation() {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let turn_id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid7");
    let empty = ScrubbedTurn::scrub(turn_id.clone(), &scrub, "  ".into(), String::new(), false);
    assert_eq!(turn_query_text(&empty), "");
    let assistant_only = ScrubbedTurn::scrub(
        turn_id.clone(),
        &scrub,
        String::new(),
        "only answer".into(),
        false,
    );
    assert_eq!(turn_query_text(&assistant_only), "only answer");

    // Odd leading ASCII byte ensures `TURN_QUERY_MAX_BYTES` lands inside a 2-byte UTF-8 char.
    let mut long_utf8 = String::from("a");
    long_utf8.push_str(&"é".repeat(TURN_QUERY_MAX_BYTES));
    let long = ScrubbedTurn::scrub(turn_id, &scrub, long_utf8, "done".into(), false);
    let trimmed = turn_query_text(&long);
    assert_eq!(
        trimmed.len(),
        TURN_QUERY_MAX_BYTES - 1,
        "whole characters, inside TURN_QUERY_MAX_BYTES"
    );
}

// Value: protects=an extraction request always fits the model that reads it;
// fails_when=the facts may fill more than the turn and the instructions leave;
// seam=the prompt built from as many of the longest lines as the budget admits.
#[test]
fn the_facts_a_turn_leaves_room_for_never_overfill_the_request() {
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let turn_of = |said: String| {
        let id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid7");
        ScrubbedTurn::scrub(id, &scrub, said, "Noted.".into(), false)
    };
    let turn = turn_of("Staging moved. ".repeat(1_000));
    let budget = prompt::facts_budget(&turn);
    let fact = ExistingFact {
        id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("uuid7"),
        content: "f".into(),
        updated_at: SETTLED + jiff::SignedDuration::from_secs(1),
    };
    let most = budget / (prompt::FACT_LINE_EXTRA_BYTES + fact.content.len());

    let prompt = prompt::build_reconcile_prompt(&vec![fact; most], &turn, SETTLED);

    assert!(
        most > 5_000,
        "{most} short facts fit beside an ordinary turn"
    );
    assert!(prompt.len() <= 272_000, "{} bytes", prompt.len());
    assert_eq!(
        prompt::facts_budget(&turn_of("x".repeat(272_000))),
        0,
        "a turn that fills the request leaves no room"
    );
}

#[test]
fn reconcile_actions_and_mutations_cover_add_update_and_delete() {
    let existing = vec![
        ExistingFact {
            id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("id1"),
            content: "old".into(),
            updated_at: SETTLED,
        },
        ExistingFact {
            id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e02").expect("id2"),
            content: "remove".into(),
            updated_at: SETTLED,
        },
    ];
    let actions = openai::parse_actions(
        r#"{"actions":[{"op":"ADD","text":"fresh"},{"op":"UPDATE","id":0,"text":"newer"},{"op":"DELETE","id":1}]}"#,
        existing.len(),
    )
    .expect("actions parse");
    assert_eq!(collect_texts(&actions), vec!["fresh", "newer"]);
    let mutations = prepare_mutations(
        &existing,
        actions,
        vec!["[1]".into(), "[2]".into()],
        (SETTLED, true),
    );
    assert!(matches!(
        mutations.as_slice(),
        [
            PreparedMutation::Insert { shared: true, .. },
            PreparedMutation::Update { shared: true, .. },
            PreparedMutation::Delete { .. }
        ]
    ));
    let skipped = prepare_mutations(
        &existing,
        vec![
            ReconcileAction::Add {
                text: "no-embed".into(),
            },
            ReconcileAction::Update {
                index: 99,
                text: "oob".into(),
            },
            ReconcileAction::Delete { index: 99 },
        ],
        Vec::new(),
        (SETTLED, false),
    );
    assert_eq!(skipped.len(), 0);
}

// Value: protects=a turn that waited out an outage does not undo what was
// learned since; fails_when=its change to a newer fact is written, or the model
// is not told which facts are newer; seam=the prompt and the prepared writes.
#[test]
fn a_late_turn_leaves_newer_facts_alone() {
    let fact = |content: &str, updated_at| ExistingFact {
        id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("uuid7"),
        content: content.into(),
        updated_at,
    };
    let later = SETTLED + jiff::SignedDuration::from_secs(1);
    let existing = [
        fact("Staging is eu-west.", later),
        fact("CI is slow.", SETTLED),
    ];
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid7");
    let turn = ScrubbedTurn::scrub(
        id,
        &scrub,
        "Staging is us-east.".into(),
        String::new(),
        false,
    );

    let prompt = prompt::build_reconcile_prompt(&existing, &turn, SETTLED);
    assert!(prompt.contains("0 (newer than this turn): Staging is eu-west.\n1: CI is slow."));

    // A turn nothing was forgotten since says nothing of it.
    assert!(!prompt.contains("- Staging is eu-west."));
    let mut told = turn.clone();
    told.forgotten = vec![scrub.clean("Staging is eu-west.".to_owned())];
    let prompt = prompt::build_reconcile_prompt(&existing, &told, SETTLED);
    assert!(prompt.contains(
        "</existing_memories>\n\n<forgotten>\n- Staging is eu-west.\n</forgotten>\n\n<turn>"
    ));
    assert!(prompt::facts_budget(&told) < prompt::facts_budget(&turn));

    let change = |index| ReconcileAction::Update {
        index,
        text: "changed".into(),
    };
    let mutations = prepare_mutations(
        &existing,
        vec![change(0), ReconcileAction::Delete { index: 0 }, change(1)],
        vec!["[1]".into(), "[2]".into()],
        (SETTLED, false),
    );
    assert!(matches!(
        mutations.as_slice(),
        [PreparedMutation::Update { embedding, .. }] if embedding == "[2]"
    ));
}

#[tokio::test]
async fn openai_embed_handles_timeout_transport_and_bad_payloads() {
    use std::time::Duration;

    use af_crypto::secret::SecretString;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig};
    use crate::backend::BackendError;

    let key = SecretString::new("sk-test".into());
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test client for OpenAI error paths"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let mk_cfg = |base: String| HybridConfig {
        openai_base_url: base,
        llm_model: DEFAULT_LLM_MODEL.into(),
        embed_model: DEFAULT_EMBED_MODEL.into(),
    };

    let err = openai::embed_one(
        &client,
        &mk_cfg("http://127.0.0.1:1/v1".into()),
        &key,
        "hi",
        Duration::from_millis(50),
    )
    .await
    .expect_err("closed port is unavailable");
    assert!(matches!(err, BackendError::Transport(_)));

    let bad_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let bad_addr = bad_listener.local_addr().expect("addr");
    let bad_srv = tokio::spawn(async move {
        if let Ok((mut s, _)) = bad_listener.accept().await {
            let mut buf = [0_u8; 512];
            drop(s.read(&mut buf).await);
            drop(
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nnotjson")
                    .await,
            );
        }
    });
    let err = openai::embed_one(
        &client,
        &mk_cfg(format!("http://{bad_addr}/v1")),
        &key,
        "hi",
        Duration::from_secs(1),
    )
    .await
    .expect_err("invalid JSON is BadResponse");
    assert!(matches!(err, BackendError::Decode(_)));
    bad_srv.abort();

    let hang_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let hang_addr = hang_listener.local_addr().expect("addr");
    let hang_srv = tokio::spawn(async move {
        if let Ok((_s, _)) = hang_listener.accept().await {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    let err = openai::embed_one(
        &client,
        &mk_cfg(format!("http://{hang_addr}/v1")),
        &key,
        "hi",
        Duration::from_millis(20),
    )
    .await
    .expect_err("hanging server times out");
    assert!(matches!(err, BackendError::Timeout));
    hang_srv.abort();

    let dead_env = af_core::env::MapEnv::from_pairs([(
        afd_db::config::DbRole::Api.url_knob(),
        "postgres://127.0.0.1:1/none",
    )]);
    let dead_pool = afd_db::config::PoolConfig::resolve(&dead_env, afd_db::config::DbRole::Api)
        .expect("lazy dead pool");
    let dead_db = afd_db::Db::unreachable(&dead_pool);
    let scope = crate::backend::MemoryScope {
        workspace_id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("ws"),
        fleet_id: Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e02").expect("fl"),
        include_shared: false,
    };
    super::store::apply_mutations(
        &dead_db,
        &af_crypto::entropy::Entropy::new(),
        &scope,
        Vec::new(),
        jiff::Timestamp::UNIX_EPOCH,
        None,
    )
    .await
    .expect("empty mutations short-circuit");
    assert!(matches!(
        super::store::db_err(sqlx::Error::PoolTimedOut),
        BackendError::Datastore { refused: false, .. }
    ));
    assert!(matches!(
        super::store::db_err(sqlx::Error::RowNotFound),
        BackendError::Datastore { refused: true, .. }
    ));
}

#[derive(Debug)]
struct StubDbError(&'static str);

impl std::fmt::Display for StubDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for StubDbError {}

impl sqlx::error::DatabaseError for StubDbError {
    fn message(&self) -> &str {
        self.0
    }
    fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.0))
    }
    fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
        self
    }
    fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
        self
    }
    fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
        self
    }
    fn kind(&self) -> sqlx::error::ErrorKind {
        sqlx::error::ErrorKind::Other
    }
}

#[test]
fn db_err_classifies_sqlstate_codes() {
    assert!(matches!(
        super::store::db_err(sqlx::Error::Database(Box::new(StubDbError("53300")))),
        crate::BackendError::Datastore { refused: false, .. }
    ));
    assert!(matches!(
        super::store::db_err(sqlx::Error::Database(Box::new(StubDbError("22P02")))),
        crate::BackendError::Datastore { refused: true, .. }
    ));
    // A read-only server during a failover, and a privilege missing after a
    // deploy: neither is the turn's fault, so neither gives it up.
    for passing in ["25006", "42501"] {
        let failure = super::store::db_err(sqlx::Error::Database(Box::new(StubDbError(passing))));
        assert!(!failure.is_final(), "{passing}: {failure}");
    }
}
