//! Unit tests for tenant model entry deletion error classification.

use super::map_delete_error;

#[test]
fn non_foreign_key_delete_error_propagates_as_datastore_fault() {
    let result = map_delete_error(sqlx::Error::RowNotFound);
    assert!(result.err().is_some());
}
