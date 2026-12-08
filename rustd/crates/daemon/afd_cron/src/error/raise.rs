//! How a failure becomes an [`Error`]: the lifts, and the raisers that bind data.

use super::{Error, ErrorKind};

af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    afd_turns::Error => TurnWrite,
    af_crypto::error::Error => Identifier,
    serde_json::Error => Json,
);

/// Reports a statement that failed, naming what it was doing.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| ErrorKind::Query { context, source }.into()
}

/// Refuses a schedule row this build cannot make sense of, naming the column.
pub(crate) fn row_unreadable(column: &'static str) -> Error {
    ErrorKind::RowUnreadable { column }.into()
}

/// One error of every kind, for tests that walk the whole surface.
#[cfg(feature = "test-util")]
#[must_use]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    let mut kinds = wrapping_kinds();
    kinds.push((
        "row unreadable",
        row_unreadable(super::COLUMN_DESIRED_STATUS),
    ));
    kinds
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
fn wrapping_kinds() -> Vec<(&'static str, Error)> {
    let datastore = afd_db::error::missing_url(afd_db::DbRole::Default);
    let turn = turn_sample("query");
    let turn_gone = turn_sample("datastore");
    let identifier =
        af_crypto::secret::Kek::from_hex("not-hex").expect_err("a non-hex key is refused");
    vec![
        (
            "datastore",
            ErrorKind::Datastore { source: datastore }.into(),
        ),
        (
            "query",
            query("reading the schedule row")(sqlx::Error::RowNotFound),
        ),
        (
            "identifier",
            ErrorKind::Identifier { source: identifier }.into(),
        ),
        ("turn write", ErrorKind::TurnWrite { source: turn }.into()),
        (
            "turn gone",
            ErrorKind::TurnWrite { source: turn_gone }.into(),
        ),
        (
            "json",
            ErrorKind::Json {
                source: serde_json::from_str::<u8>("not a number")
                    .expect_err("text is not a number"),
            }
            .into(),
        ),
    ]
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
fn turn_sample(label: &str) -> afd_turns::Error {
    afd_turns::error::one_of_each_kind()
        .into_iter()
        .find(|(named, _)| *named == label)
        .map(|(_, error)| error)
        .expect("afd_turns declares this kind")
}
