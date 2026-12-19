//! How a failure becomes an [`Error`]: the lifts, and the raiser that binds data.
//!
//! Split from the type itself so [`super`] holds the vocabulary — the kinds,
//! and the one table pairing each with its code and sentence — while this holds
//! the ways to produce one. A reader asking "what can go wrong here" and a
//! reader asking "where does this get raised" are looking for different things.

use afd_state::FleetStatus;

use super::{COLUMN_STATUS, Error, ErrorKind, Result};

// Every lift is a `From`, so `?` does the conversion at the call site and no
// `map_err` appears on a path that adds nothing (`RUST_ERROR_STANDARD` rule 2).
// `sqlx::Error` is deliberately absent: a statement failure carries WHICH
// statement, which is context only the call site knows, so it goes through
// [`query`] instead of a blanket lift.
af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    afd_vault::Error => Vault,
    afd_turns::Error => TurnWrite,
    af_fleet_runtime::Error => ConfigUnreadable,
    af_crypto::error::Error => Entropy,
    af_core::error::Error => Identifier,
    afd_outbound::error::Error => Delivery,
);

/// Reports a statement that failed, naming what it was doing.
///
/// The one `map_err` this crate keeps, and it earns its place by ADDING the
/// operation name — a fact the driver's error cannot carry and the call site
/// alone knows (`RUST_ERROR_STANDARD` rule 3). The `sqlx::Error` is kept as the
/// `source`, never stringified into a message.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| ErrorKind::Query { context, source }.into()
}

/// Refuses a fleet row this build cannot make sense of, naming the column.
///
/// Not a default, for the reason [`afd_state::FleetStatus::parse`]
/// gives about its own half: a newer daemon's status read as `archived` here
/// would let this one act on a state it does not understand. The delivery is
/// refused and the column is named, so an operator has somewhere to look.
pub(crate) fn row_unreadable(column: &'static str) -> Error {
    ErrorKind::RowUnreadable { column }.into()
}

/// A trigger row's stored kind this build cannot read. The cause keeps only
/// serde's position and expected type, never the stored text.
pub(crate) fn stored_trigger(source: serde_json::Error) -> Error {
    ErrorKind::TriggerUnreadable {
        source: af_core::json::Unreadable::from(source),
    }
    .into()
}

/// A fleet status as a row stores it, refused rather than defaulted — see
/// [`row_unreadable`].
pub(crate) fn stored_status(stored: &str) -> Result<FleetStatus> {
    FleetStatus::parse(stored).ok_or_else(|| row_unreadable(COLUMN_STATUS))
}

/// One [`Error`] of every kind, labelled, for a suite that grades the surface.
///
/// The seam `afd_db`, `afd_connector` and `afd_cron` already carry, and for
/// their argument: the accessors on an error type — its code,
/// its sentence, its rendering, whether a retry could help — are what a person
/// reads at three in the morning and are exactly what the happy path never
/// touches. A sample built here rather than in the suite means adding a variant
/// without a sample is a change in THIS file, next to the variant.
///
/// Every source is produced by asking a sibling crate to refuse something it
/// documents as refusable, so no failure is fabricated and none needs a
/// datastore.
///
/// [`ErrorKind::TurnWrite`] appears twice on purpose. Its answer branches on
/// `afd_turns::Error::is_datastore_unavailable`, so one sample would
/// leave half of that decision — and the 503-versus-500 the HTTP edge turns
/// on — unread.
///
/// # Panics
/// When a sibling crate stops refusing an input this builder relies on being
/// refused. That is a change in that crate's contract rather than a runtime
/// condition, and stopping here names it at the sample rather than at whichever
/// assertion happens to read the wrong value first.
#[cfg(feature = "test-util")]
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    use af_core::id::Uuid7;

    const COLUMN_WORKSPACE: &str = "workspace_id";

    let datastore = afd_db::error::missing_url(afd_db::DbRole::Default);
    let vault = afd_vault::SecretName::parse("").expect_err("an empty secret name is refused");
    let vault_outage =
        afd_vault::Error::from(afd_db::error::missing_url(afd_db::DbRole::Default));
    let config =
        af_fleet_runtime::FleetName::parse("").expect_err("an empty fleet name is refused");
    let identifier = Uuid7::parse("").expect_err("an empty identifier is refused");
    let trigger = serde_json::from_value::<af_wire::trigger_verb::TriggerKind>(
        serde_json::Value::from("carrier-pigeon"),
    )
    .expect_err("an unknown trigger kind is refused");
    let (entropy, control) = af_crypto::entropy::Entropy::new_mocked();
    control.fail_next();
    let entropy = entropy
        .uuid_randomness()
        .expect_err("a mocked source told to fail refuses the draw");
    let (mut ledger_outages, ledger_answered): (Vec<_>, Vec<_>) =
        afd_outbound::error::one_of_each_kind()
            .into_iter()
            .partition(|(_label, error)| {
                error.code() == af_core::error_code::INTERNAL_DB_UNAVAILABLE
            });
    let ledger_outage = ledger_outages
        .pop()
        .expect("afd_outbound declares an outage kind")
        .1;
    let ledger_answered = ledger_answered
        .into_iter()
        .next()
        .expect("afd_outbound declares a kind that is not an outage")
        .1;

    // Partitioned in one pass rather than searched twice: `afd_turns::Error`
    // is not `Clone`, so a second search over the same vector would have to
    // rebuild it and the two halves could come from different samples.
    //
    // Chosen by what each side ANSWERS, never by position: the two ledger
    // failures this crate samples stand for "retry me" and "do not retry, and
    // do not learn why", and a `pop()` would have bound whichever kind the
    // ledger happens to list last — so a reordering there would silently move
    // this crate's opaque sample onto the database-error sentence.
    let (mut outages, answered): (Vec<_>, Vec<_>) = afd_turns::error::one_of_each_kind()
        .into_iter()
        .partition(|(_label, error)| error.is_datastore_unavailable());
    let unreachable = outages
        .pop()
        .expect("afd_turns declares an unavailable kind")
        .1;
    let answered = answered
        .into_iter()
        .find(|(_label, error)| error.code() == af_core::error_code::INTERNAL_OPERATION_FAILED)
        .expect("afd_turns declares a kind that is opaque rather than an outage")
        .1;

    vec![
        (
            "datastore",
            ErrorKind::Datastore { source: datastore }.into(),
        ),
        (
            "query",
            query("reading the fleet row")(sqlx::Error::RowNotFound),
        ),
        ("vault", ErrorKind::Vault { source: vault }.into()),
        (
            "vault unreachable",
            ErrorKind::Vault {
                source: vault_outage,
            }
            .into(),
        ),
        (
            "turn unreachable",
            ErrorKind::TurnWrite {
                source: unreachable,
            }
            .into(),
        ),
        (
            "turn answered",
            ErrorKind::TurnWrite { source: answered }.into(),
        ),
        (
            "config unreadable",
            ErrorKind::ConfigUnreadable { source: config }.into(),
        ),
        ("row unreadable status", row_unreadable(COLUMN_STATUS)),
        ("row unreadable workspace", row_unreadable(COLUMN_WORKSPACE)),
        ("trigger unreadable", stored_trigger(trigger)),
        ("entropy", ErrorKind::Entropy { source: entropy }.into()),
        (
            "identifier",
            ErrorKind::Identifier { source: identifier }.into(),
        ),
        (
            "delivery unreachable",
            ErrorKind::Delivery {
                source: ledger_outage,
            }
            .into(),
        ),
        (
            "delivery answered",
            ErrorKind::Delivery {
                source: ledger_answered,
            }
            .into(),
        ),
    ]
}
