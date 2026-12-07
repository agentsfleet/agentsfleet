//! Durable objective refusals, distinct from the current execution run.

use super::ErrorCode;

/// No task belongs to the authorized workspace and fleet.
pub const DURABLE_TASK_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-DT-001");
/// The objective changed or no longer permits the requested transition.
pub const DURABLE_TASK_STALE_STATE: ErrorCode = ErrorCode::declare("UZ-DT-002");
/// An existing interpretation or operation was replayed with different content.
pub const DURABLE_TASK_REPLAY_CONFLICT: ErrorCode = ErrorCode::declare("UZ-DT-003");
/// The requested objective has no accepted native target binding.
pub const DURABLE_TASK_INVALID_TARGET: ErrorCode = ErrorCode::declare("UZ-DT-004");
/// A task allowance or the unfinished-objective capacity was exhausted.
pub const DURABLE_TASK_LIMIT_EXHAUSTED: ErrorCode = ErrorCode::declare("UZ-DT-005");
/// A reviewed decision profile, confirmed funding or its platform key is unavailable.
pub const DURABLE_TASK_DECISION_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-DT-006");
/// Ambiguous intent or association requires clarification before changing work.
pub const DURABLE_TASK_INPUT_AMBIGUOUS: ErrorCode = ErrorCode::declare("UZ-DT-007");
/// The retained checkpoint cannot safely restore this task generation.
pub const DURABLE_TASK_CHECKPOINT_INCOMPATIBLE: ErrorCode = ErrorCode::declare("UZ-DT-008");
/// Checkpoint storage or a registered immutable object is unavailable.
pub const DURABLE_TASK_STORAGE_UNAVAILABLE: ErrorCode = ErrorCode::declare("UZ-DT-009");
/// Publication may have happened; reconcile its immutable intent before continuing.
pub const DURABLE_TASK_EFFECT_UNCERTAIN: ErrorCode = ErrorCode::declare("UZ-DT-010");
/// Another capture still holds the repository base this plan reuses; plan again
/// once it is saved or its holder's transfer window ends.
pub const DURABLE_TASK_BASE_PENDING: ErrorCode = ErrorCode::declare("UZ-DT-011");

/// A conditional task mutation named an old resource version.
pub const DURABLE_TASK_PRECONDITION_FAILED: ErrorCode = ErrorCode::declare("UZ-DT-013");
