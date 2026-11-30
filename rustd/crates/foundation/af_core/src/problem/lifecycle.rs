//! Safe caller guidance for a person's create, change and delete of a fleet.

use super::Problem;
use crate::error_code;

pub(super) const LIFECYCLE: &[Problem] = &[
    Problem {
        code: error_code::FLEET_STATE,
        status: 409,
        title: "Fleet state conflict",
        hint: "Wait for the current work to finish or stop it before changing the fleet.",
        user_message: Some("Finish or stop the current work before changing this fleet."),
    },
    Problem {
        code: error_code::FLEET_STALE,
        status: 412,
        title: "Fleet version changed",
        hint: "Refetch the current resource and retry with its ETag.",
        user_message: Some("This fleet changed. Review the latest version."),
    },
    Problem {
        code: error_code::FLEET_PRECONDITION,
        status: 428,
        title: "Fleet version required",
        hint: "Send the resource ETag in If-Match.",
        user_message: Some("Reload this fleet before saving changes."),
    },
    Problem {
        code: error_code::FLEET_REPLAY,
        status: 409,
        title: "Operation key conflict",
        hint: "Reuse a key only for the same normalized request and actor.",
        user_message: Some("That operation key already belongs to a different request."),
    },
    Problem {
        code: error_code::FLEET_MODEL,
        status: 409,
        title: "Fleet model unavailable",
        hint: "Choose an eligible model configured by the workspace owner.",
        user_message: Some("Choose an available model."),
    },
    Problem {
        code: error_code::FLEET_GONE,
        status: 410,
        title: "Fleet purged",
        hint: "This operation was accepted before its resource was deleted. Start a new operation.",
        user_message: Some("This fleet was deleted."),
    },
];
