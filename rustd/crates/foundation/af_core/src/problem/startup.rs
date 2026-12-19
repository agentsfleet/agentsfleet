//! Startup failure problem entries (`UZ-STARTUP-*`).

use super::Problem;
use crate::error_code;

pub(super) const STARTUP: &[Problem] = &[
    Problem {
        code: error_code::STARTUP_ENV_CHECK,
        status: 500,
        title: "Required settings missing",
        hint: "Required environment variables are missing. Run 'agentsfleetd doctor' to see which ones.",
        // Pre-listen: this is reported to the product analytics and to stderr,
        // never as an HTTP response, so there is no dashboard to render a
        // sentence into.
        user_message: None,
    },
    Problem {
        code: error_code::STARTUP_DB_CONNECT,
        status: 500,
        title: "Data service unavailable",
        hint: "Database is unreachable. Check that DATABASE_URL is set and the database accepts connections.",
        user_message: None,
    },
    Problem {
        code: error_code::STARTUP_MIGRATION_CHECK,
        status: 500,
        title: "Stored data is not ready",
        hint: "Database migration state could not be verified. Check database connectivity.",
        user_message: None,
    },
    Problem {
        code: error_code::STARTUP_BUS_CONNECT,
        status: 500,
        title: "Event service unavailable",
        hint: "The message bus is unreachable. Check that NATS_URL is set and a NATS seed accepts connections. Run 'agentsfleetd doctor' to verify.",
        user_message: None,
    },
    Problem {
        code: error_code::STARTUP_SYSTEM_WORKSPACE,
        status: 500,
        title: "System workspace configuration invalid",
        hint: "The workspace named by PLATFORM_ADMIN_WORKSPACE_ID must hold no fleets, and every active platform default must source from it.",
        user_message: None,
    },
];
