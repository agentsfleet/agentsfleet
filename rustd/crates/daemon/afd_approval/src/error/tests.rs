use std::error::Error as _;

use af_core::error_code;

use super::raise::{query, row_malformed};

#[test]
fn statement_and_row_failures_keep_context_and_the_postgres_cause() {
    let statement = query("resolve decision")(sqlx::Error::RowNotFound);
    assert_eq!(statement.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(
        statement.detail(),
        "The approval could not be read or recorded"
    );
    assert!(!statement.is_datastore_unavailable());
    assert!(statement.to_string().contains("resolve decision"));
    assert!(statement.source().is_some());

    let row = row_malformed("status")(sqlx::Error::ColumnNotFound("status".into()));
    assert_eq!(row.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert!(row.to_string().contains("status"));
    assert!(row.source().is_some());
}

#[test]
fn timer_failures_delegate_code_detail_and_availability() -> Result<(), &'static str> {
    let unavailable_cron = afd_cron::error::one_of_each_kind()
        .into_iter()
        .find(|(label, _)| *label == "datastore")
        .map(|(_, error)| error)
        .ok_or("afd_cron declares a datastore kind")?;
    let unavailable = super::Error::from(unavailable_cron);
    assert_eq!(unavailable.code(), error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(unavailable.is_datastore_unavailable());
    assert!(unavailable.source().is_some());

    let query_cron = afd_cron::error::one_of_each_kind()
        .into_iter()
        .find(|(label, _)| *label == "query")
        .map(|(_, error)| error)
        .ok_or("afd_cron declares a query kind")?;
    let expected_code = query_cron.code();
    let expected_detail = query_cron.detail();
    let lifted = super::Error::from(query_cron);
    assert_eq!(lifted.code(), expected_code);
    assert_eq!(lifted.detail(), expected_detail);
    assert!(!lifted.is_datastore_unavailable());
    assert!(lifted.source().is_some());
    Ok(())
}
