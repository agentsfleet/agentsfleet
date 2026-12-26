//! A person's create, change and delete of a fleet: the conflicts whose
//! remedies differ from a run's failures. `UZ-FLEET-*`, its own family.
//!
//! `UZ-FLEET-001` stays unassigned; fleet state conflicts answer
//! `UZ-AGT-012` or `UZ-FLEET-002`.

use super::ErrorCode;

/// The fleet's resource version changed since the caller read it.
pub const FLEET_STALE: ErrorCode = ErrorCode::declare("UZ-FLEET-002");

/// A change to the fleet omitted its required version.
pub const FLEET_PRECONDITION: ErrorCode = ErrorCode::declare("UZ-FLEET-003");

/// A fleet create's operation key carried different inputs or another person.
pub const FLEET_REPLAY: ErrorCode = ErrorCode::declare("UZ-FLEET-004");

/// The requested or selected model is missing or ineligible for this workspace.
pub const FLEET_MODEL: ErrorCode = ErrorCode::declare("UZ-FLEET-005");

/// An accepted fleet create points at a fleet deleted within the key's window.
pub const FLEET_GONE: ErrorCode = ErrorCode::declare("UZ-FLEET-006");
