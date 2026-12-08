use super::{DELETE_ONE, INSERT, LIST_FOR_FLEET, LOCK_ONE, SELECT_ONE, UPDATE_CHANGE};

/// Every column the schedule decoder reads, in the order each statement spells them.
const ROW_COLUMNS: &str = "id, fleet_id, source, cron_expression, timezone, message, once, \
     exact_timing, max_iterations, daemon, desired_status, resource_version, \
     created_at, updated_at";

fn folded(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_schedule_statement_returns_the_row_columns() {
    let expected = folded(ROW_COLUMNS);
    for statement in [
        SELECT_ONE,
        LOCK_ONE,
        LIST_FOR_FLEET,
        INSERT,
        UPDATE_CHANGE,
        DELETE_ONE,
    ] {
        assert!(folded(statement).contains(&expected), "{statement}");
        assert!(folded(statement).contains("next_fire_at"), "{statement}");
    }
}

#[test]
fn every_stamp_reads_the_database_clock() {
    assert!(folded(INSERT).contains("now(), now()"), "{INSERT}");
    assert!(
        folded(UPDATE_CHANGE).contains("updated_at = now()"),
        "{UPDATE_CHANGE}"
    );
}
