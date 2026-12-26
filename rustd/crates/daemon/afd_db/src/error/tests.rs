use super::{database_answer, is_bound_reached, is_connection_lost, query_answer, query_code};

#[test]
fn query_code_and_answer_map_bounds_to_unavailable_and_other_errors_to_query() {
    use af_core::error_code;

    for code in ["55P03", "57014"] {
        let bound = database_answer(code);
        assert_eq!(query_code(&bound), error_code::INTERNAL_DB_UNAVAILABLE);
        assert_eq!(
            query_answer(&bound, error_code::INTERNAL_DB_QUERY, "busy", "failed"),
            (error_code::INTERNAL_DB_UNAVAILABLE, "busy"),
        );
    }
    let defect = database_answer("23505");
    assert_eq!(query_code(&defect), error_code::INTERNAL_DB_QUERY);
    assert_eq!(
        query_answer(&defect, error_code::INTERNAL_DB_QUERY, "busy", "failed"),
        (error_code::INTERNAL_DB_QUERY, "failed"),
    );
}

#[test]
fn a_connection_that_dies_mid_query_is_lost() {
    let reset = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset by peer");
    assert!(is_connection_lost(&sqlx::Error::Io(reset)));
    assert!(is_connection_lost(&sqlx::Error::PoolClosed));
    assert!(is_connection_lost(&sqlx::Error::PoolTimedOut));
    assert!(is_connection_lost(&sqlx::Error::WorkerCrashed));
}

#[test]
fn a_connection_exception_or_shutdown_answer_is_lost() {
    for code in ["08006", "08003", "57P01", "57P02", "57P03"] {
        assert!(
            is_connection_lost(&database_answer(code)),
            "{code} is an outage"
        );
    }
}

#[test]
fn a_statement_defect_is_not_an_outage() {
    for code in ["23505", "42601", "22P02"] {
        assert!(
            !is_connection_lost(&database_answer(code)),
            "{code} is a defect"
        );
    }
    assert!(!is_connection_lost(&sqlx::Error::RowNotFound));
}

#[test]
fn a_lock_or_statement_bound_is_reached_and_nothing_else_is() {
    for code in ["55P03", "57014"] {
        assert!(
            is_bound_reached(&database_answer(code)),
            "{code} is a bound"
        );
        assert!(
            !is_connection_lost(&database_answer(code)),
            "{code} is no outage"
        );
    }
    for code in ["57P01", "08006", "23505", "53300"] {
        assert!(
            !is_bound_reached(&database_answer(code)),
            "{code} is no bound"
        );
    }
    assert!(!is_bound_reached(&sqlx::Error::PoolTimedOut));
}
