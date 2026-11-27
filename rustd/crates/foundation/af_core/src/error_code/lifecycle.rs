//! A person's create, change and delete of a fleet: the conflicts whose
//! remedies differ from a run's failures. `UZ-AGT-*`, the fleet's own family.

use super::ErrorCode;

/// Lifecycle or queued work prevents this change to the fleet.
pub const FLEET_STATE: ErrorCode = ErrorCode::declare("UZ-AGT-026");

/// The fleet's resource version changed since the caller read it.
pub const FLEET_STALE: ErrorCode = ErrorCode::declare("UZ-AGT-027");

/// A change to the fleet omitted its required version.
pub const FLEET_PRECONDITION: ErrorCode = ErrorCode::declare("UZ-AGT-028");

/// A fleet create's operation key carried different inputs or another person.
pub const FLEET_REPLAY: ErrorCode = ErrorCode::declare("UZ-AGT-029");

/// The requested or selected model is missing or ineligible for this workspace.
pub const FLEET_MODEL: ErrorCode = ErrorCode::declare("UZ-AGT-030");

/// An accepted fleet create points at a fleet deleted within the key's window.
pub const FLEET_GONE: ErrorCode = ErrorCode::declare("UZ-AGT-031");
