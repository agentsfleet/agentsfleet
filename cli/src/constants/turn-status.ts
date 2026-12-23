// Wire-level status values written to thread.turns by the server
// writepath. The CLI reads these for renderStatus (color/glyph mapping)
// and for terminal-status detection in the steer round-trip.
//
// Server-side analog: rustd/crates/foundation/af_core/src/turn.rs, module `status`
//   - GATE_BLOCKED ("gate_blocked"): writepath blocked the turn
//     before execution (e.g. tenant balance < est_total).
//   - The "processed" and "fleet_error" terminal statuses are set by
//     the runner when the fleet loop completes.
//
// RULE UFS — every emit site reads from here. Identifiers mirror the
// daemon's constant naming so a cross-runtime rename surfaces on either side.

export const TURN_STATUS = Object.freeze({
  PROCESSED: "processed",
  FLEET_ERROR: "fleet_error",
  GATE_BLOCKED: "gate_blocked",
  WAITING: "waiting",
  SLEEPING: "sleeping",
  CANCELLED: "cancelled",
  RECORDED: "recorded",
  QUEUED: "queued",
  RECEIVED: "received",
});

export const isTerminalTurnStatus = (status: string): boolean =>
  status === TURN_STATUS.PROCESSED ||
  status === TURN_STATUS.FLEET_ERROR ||
  status === TURN_STATUS.GATE_BLOCKED ||
  status === TURN_STATUS.WAITING ||
  status === TURN_STATUS.SLEEPING ||
  status === TURN_STATUS.CANCELLED;
