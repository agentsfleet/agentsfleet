use std::error::Error as _;

use af_core::error_code;

use super::raise::query;

#[test]
fn statement_failures_keep_context_and_the_postgres_cause() {
    let statement = query("resolve decision")(sqlx::Error::RowNotFound);
    assert_eq!(statement.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(
        statement.detail(),
        "The approval could not be read or recorded"
    );
    assert!(!statement.is_datastore_unavailable());
    assert!(statement.to_string().contains("resolve decision"));
    assert!(statement.source().is_some());
}
