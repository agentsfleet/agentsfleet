//! The parts of the ledger that decide something without a datastore: the
//! producer vocabulary, the reply binds, and the digest a retry is checked
//! against.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use af_core::id::Uuid7;

use af_wire::turn::TurnKind;

use super::admit::ReplyBinds;
use super::budget::DEPLOYMENT_BACKLOG_BUDGET;
use super::{Budgets, IncomingTurn, Key, Producer, Reply};

/// Every producer, so spelling and key ownership stay exhaustive.
///
/// Written out rather than derived: a variant added without a spelling here
/// fails to compile at the `match` in [`Producer::as_str`] and fails the
/// count below, which is two failures naming the same omission.
const EVERY_PRODUCER: [Producer; 11] = [
    Producer::Steer,
    Producer::Webhook,
    Producer::WebhookApp,
    Producer::ScheduleFire,
    Producer::TimerFire,
    Producer::QuestionAnswer,
    Producer::DurableTaskContinuation,
    Producer::DurableTaskReport,
    Producer::SlackMention,
    Producer::SubagentInvoke,
    Producer::SubagentMessage,
];

/// Fixed, because [`reply`]'s digest test pins a digest over these.
static FLEET: LazyLock<Uuid7> =
    LazyLock::new(|| afd_db::test_util::fixed_id("019feca5-bc9b-72e8-b71f-e2714f6b0120"));
static WORKSPACE: LazyLock<Uuid7> =
    LazyLock::new(|| afd_db::test_util::fixed_id("019feca5-bc9b-72e8-b71f-e2714f6b0121"));
static OTHER_WORKSPACE: LazyLock<Uuid7> =
    LazyLock::new(|| afd_db::test_util::fixed_id("019feca5-bc9b-72e8-b71f-e2714f6b0999"));

/// A turn whose fields a test then varies one at a time.
fn sample() -> IncomingTurn<'static> {
    IncomingTurn {
        producer: Producer::Webhook,
        key: Key::Repeated("fleet-1:delivery-9"),
        fleet: &FLEET,
        workspace: &WORKSPACE,
        actor: "steer:user_1",
        event_type: TurnKind::Webhook,
        request_json: r#"{"message":"hello"}"#,
        reply: Reply::None,
        sender_id: None,
    }
}

/// No two producers share a spelling.
///
/// The spelling is half of the dedup key, so two producers spelling
/// themselves the same would silently deduplicate against each other: a
/// webhook delivery id equal to a schedule message id would run once instead
/// of twice. A unique index cannot catch that, because to Postgres the two
/// rows ARE the same key.
#[test]
fn every_producer_spells_itself_and_no_two_spell_alike() {
    let spellings: BTreeSet<&str> = EVERY_PRODUCER.iter().map(|p| p.as_str()).collect();
    assert_eq!(
        spellings.len(),
        EVERY_PRODUCER.len(),
        "two producers share a spelling, which makes their keys collide"
    );
    for producer in EVERY_PRODUCER {
        assert!(
            !producer.as_str().is_empty(),
            "{producer:?} spells itself as nothing"
        );
    }
}

/// The same payload digests the same, whatever instant it is admitted at.
///
/// The instant is deliberately not in the digest: a sender retrying an hour
/// later sends the same delivery, and hashing the arrival time would make
/// every retry look like drift.
#[test]
fn one_payload_digests_the_same_however_often_it_is_admitted() {
    let turn = sample();
    assert_eq!(turn.payload_digest(), turn.payload_digest());
}

/// Changing any digested field changes the digest.
#[test]
fn every_digested_field_changes_the_digest() {
    let base = sample().payload_digest();
    let varied = [
        IncomingTurn {
            actor: "steer:user_2",
            ..sample()
        },
        IncomingTurn {
            event_type: TurnKind::Chat,
            ..sample()
        },
        IncomingTurn {
            workspace: &OTHER_WORKSPACE,
            ..sample()
        },
        IncomingTurn {
            request_json: r#"{"message":"goodbye"}"#,
            ..sample()
        },
    ];
    for turn in varied {
        assert_ne!(
            turn.payload_digest(),
            base,
            "a changed field left the digest alone"
        );
    }
}

/// Fields cannot slide into each other and hash alike.
///
/// The separator's whole job. Without it `connector="ab", address="c"` and
/// `connector="a", address="bc"` feed the hasher identical bytes, and a
/// redelivery whose connector gained a character would read as the same
/// payload.
#[test]
fn two_fields_cannot_slide_into_each_other() {
    let left = IncomingTurn {
        reply: Reply::To {
            connector: "ab",
            address: "c",
        },
        ..sample()
    };
    let right = IncomingTurn {
        reply: Reply::To {
            connector: "a",
            address: "bc",
        },
        ..sample()
    };
    assert_ne!(
        left.payload_digest(),
        right.payload_digest(),
        "the field separator is not doing its job"
    );
}

/// The digest is a hex-rendered SHA-256, so a column of them is fixed-width.
#[test]
fn a_digest_is_sixty_four_hex_characters() {
    let digest = sample().payload_digest();
    assert_eq!(digest.len(), 64, "SHA-256 renders as 64 hex characters");
    assert!(
        digest.chars().all(|c| c.is_ascii_hexdigit()),
        "a digest carries only hex: {digest}"
    );
}

/// The production ceiling is the declared constant, and a suite that wants
/// another has to name it.
#[test]
fn budgets_default_to_the_deployment_ceiling() {
    assert_eq!(
        Budgets::default().deployment_backlog,
        DEPLOYMENT_BACKLOG_BUDGET
    );
}

mod reply;

/// The deployment's backlog ceiling and receipt fan-out are what the ledger
/// runs under (`[turns] max_queued_turns`, `[server] max_live_activity_notices`).
#[tokio::test]
async fn configured_ceiling_and_fanout_reach_the_ledger() {
    let turns = super::Turns::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        af_crypto::entropy::Entropy::new(),
    )
    .with_budgets(Budgets {
        deployment_backlog: 7,
    })
    .with_notice_fanout(3);
    assert_eq!(turns.budgets.deployment_backlog, 7);
    assert_eq!(turns.notices().fanout(), 3);
    let defaults = super::Turns::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        af_crypto::entropy::Entropy::new(),
    );
    assert_eq!(
        defaults.budgets.deployment_backlog,
        DEPLOYMENT_BACKLOG_BUDGET
    );
    assert_eq!(
        defaults.notices().fanout(),
        crate::view::activity::DEFAULT_ACTIVITY_NOTICES
    );
}
