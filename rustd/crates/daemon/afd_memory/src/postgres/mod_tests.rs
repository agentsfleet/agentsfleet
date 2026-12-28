//! Unit tests for `PgStore` batched `BEGIN; SET LOCAL ROLE` error mapping.

use std::borrow::Cow;
use std::fmt;
use std::io;

use af_core::error::DETAIL_DATABASE_ERROR;
use af_core::error_code::{INTERNAL_DB_QUERY, MEM_UNAVAILABLE};

use super::{Failure, is_role_switch_error};
use crate::error::detail::{FORGET_FAILED, ROLE_SWITCH};

#[derive(Debug)]
struct StubDbError(&'static str);

impl fmt::Display for StubDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for StubDbError {}

impl sqlx::error::DatabaseError for StubDbError {
    fn message(&self) -> &str {
        self.0
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0))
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

fn db_error(code: &'static str) -> sqlx::Error {
    sqlx::Error::Database(Box::new(StubDbError(code)))
}

#[test]
fn begin_role_maps_role_sqlstates_to_role_switch_and_others_to_operation() {
    for code in ["42501", "22023"] {
        assert!(is_role_switch_error(&db_error(code)), "{code}");
        let op = Failure::Operator(FORGET_FAILED).begin_role(db_error(code));
        assert_eq!((op.code(), op.detail()), (MEM_UNAVAILABLE, ROLE_SWITCH));
        let runner = Failure::Runner("memory recall").begin_role(db_error(code));
        assert_eq!(
            (runner.code(), runner.detail()),
            (INTERNAL_DB_QUERY, DETAIL_DATABASE_ERROR)
        );
    }

    let admin_shutdown = db_error("57P01");
    assert!(!is_role_switch_error(&admin_shutdown));
    let op_shutdown = Failure::Operator(FORGET_FAILED).begin_role(admin_shutdown);
    assert_eq!(
        (op_shutdown.code(), op_shutdown.detail()),
        (MEM_UNAVAILABLE, FORGET_FAILED)
    );

    let io_err = sqlx::Error::Io(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "connection closed",
    ));
    assert!(!is_role_switch_error(&io_err));
    let op_io = Failure::Operator(FORGET_FAILED).begin_role(io_err);
    assert_eq!(
        (op_io.code(), op_io.detail()),
        (MEM_UNAVAILABLE, FORGET_FAILED)
    );
}
