//! The frames the daemon itself publishes on a fleet's live tail.
//!
//! The runner forwards its mid-run frames through [`af_wire::activity`]; these
//! are the daemon's own. `turn_admitted` says a person's message was accepted,
//! before any runner has it; the brackets open and close a run —
//! `turn_received` when the run verb records the row, `turn_complete` when
//! a report or a gate refusal ends it — and the gate frames say when a human
//! was asked and when they answered. All of them ride `fleet:{id}:activity`
//! beside the runner's. The dashboard's stream registry switches on every
//! `kind` spelling here (`ui/packages/app/lib/api/events.ts`); the CLI's steer
//! tail reads `turn_complete` and passes over the rest
//! (`cli/src/commands/fleet/steer-turns.ts`).
//!
//! # Every frame is self-sufficient
//!
//! A watcher folds a frame into what it shows and issues no read to complete
//! it. So the completion carries the terminal row exactly as the turns list
//! would serve it, plus the two facts about the fleet a run can change: its
//! lifecycle status, and how many approvals wait on it. The gate frames carry
//! the count for the same reason — the moment a gate opens is the moment an
//! operator watching the chat needs the "approvals waiting" link to appear.
//!
//! # `kind` leads, and that is the SSE layer's contract
//!
//! `afd_sse::frame::kind_of` names the `event:` line from the payload's
//! LEADING field. The tag attribute writes it first; nothing else here may.
//! Serialize-only on purpose: the daemon authors these and nothing parses
//! them back in this workspace, so a `Deserialize` would be a fixture nobody
//! round-trips.
//!
//! # The scope is the channel's, never the frame's
//!
//! No frame here names its fleet or workspace. The tail is one fleet's
//! channel, so the scope is known to whoever subscribed; and the workspace
//! multiplex splices `fleet_id` in as the leading key of every frame it
//! forwards (`afd_sse::Frame::tagged`). A completion that carried the row's
//! own `fleet_id` would put the key on the wire twice on that stream — the
//! same value, but a duplicate key is one a strict decoder refuses — so the
//! completion carries [`TailRow`], the turns-list row with its two scope
//! columns left off.

mod frame_text;
mod row;
pub use self::frame_text::FrameText;
pub use self::row::TailRow;

use std::borrow::Cow;

use serde::Serialize;

/// Where a fleet's counters stand, as the database has them.
///
/// Absolute, and that is the whole design. A frame carrying a DIFFERENCE has to
/// arrive exactly once to leave a client correct; a frame carrying the total
/// leaves it correct however many times it arrives, or does not. A redelivery
/// changes nothing, a dropped frame is corrected by the next one, and no
/// publisher has to know which increment is its own.
///
/// Both counters ride every frame rather than each riding the frame that moved
/// it, because they do not move together. `events_processed` is bumped
/// when a turn opens (`trg_turns_count_opened`) — at RECEIVE, not at
/// completion — while `budget_used_nanos` follows the ledger write, which may
/// update one row many times across a run. Both only ever grow — the
/// triggers add, and the backfill's conflict arm takes `GREATEST` — so a
/// client that keeps the greater of what it holds and what a frame carries is
/// right under either clock, and right when frames cross in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FleetCounters {
    /// Lifetime turn count. Server truth, never client arithmetic.
    pub events_processed: i64,
    /// Lifetime spend, in nanos.
    #[serde(with = "af_wire::nanos")]
    pub budget_used_nanos: i64,
}

/// One frame the daemon publishes on a fleet's tail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TailFrame<'a> {
    /// A committed replacement attempt; later fenced output repairs a lost hint.
    RunRestarted {
        /// Stable turn receiving the replacement attempt.
        turn_id: Cow<'a, str>,
        /// Complete decimal thread fence, safe for JavaScript comparison.
        fencing_token: Cow<'a, str>,
        /// Issue commit's stored timestamp.
        #[serde(with = "af_wire::instant")]
        restarted_at: jiff::Timestamp,
    },
    /// A committed task change invalidates the fleet's authenticated work read.
    DurableTaskChanged {
        /// The task within the fleet named by this channel.
        durable_task_id: Cow<'a, str>,
        /// The committed resource version; the frame is only a read hint.
        resource_version: u64,
    },
    /// A person's message was accepted and waits for a runner.
    ///
    /// Published once, by the steer route, after the turn commits and
    /// before the 202, so every screen on the fleet shows the message while
    /// it waits. A replayed send publishes nothing: its first send did.
    TurnAdmitted {
        /// The canonical turn identifier, the one the 202 answers with.
        turn_id: Cow<'a, str>,
        /// Who sent the message.
        actor: Cow<'a, str>,
        /// How the turn entered the system.
        event_type: Cow<'a, str>,
        /// What was typed, kept to [`FrameText`]'s bound: a message past it
        /// rides as its head, and the turn holds the whole text. Another
        /// fleet's steer leads with its sender line.
        message: Cow<'a, str>,
        /// Present, and `true`, only when `message` is the head of a longer
        /// text; read the turn for the whole of it.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        message_trimmed: bool,
        /// When the turn was recorded.
        #[serde(with = "af_wire::instant")]
        created_at: jiff::Timestamp,
    },
    /// The narrative log opened: a run is about to start.
    TurnReceived {
        /// The canonical turn identifier.
        turn_id: Cow<'a, str>,
        /// Who or what produced the turn.
        actor: Cow<'a, str>,
        /// How the turn entered the system.
        event_type: Cow<'a, str>,
        /// When the row was created.
        #[serde(with = "af_wire::instant")]
        created_at: jiff::Timestamp,
        /// What a person typed, or another fleet's sender line and words, on
        /// a steer only: absent for every other actor, for a person's text
        /// outside the bounds its route admits (the text ceiling,
        /// [`af_validate::TEXT_MAX_CHARS`], among them), or when the stored
        /// body does not parse. Kept to [`FrameText`]'s bound, as
        /// `turn_admitted`'s is.
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<Cow<'a, str>>,
        /// Present, and `true`, only when `message` is the head of a longer
        /// text; read the turn for the whole of it.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        message_trimmed: bool,
        /// Where the fleet's counters stand after this frame — absolute, so
        /// the client ASSIGNS them rather than adding to them.
        ///
        /// `None` when the read that would have filled them did not answer.
        /// A frame is best-effort (see the module docs) and a counter the
        /// daemon could not read is better absent than guessed: the client
        /// leaves the figures it already has standing.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// The narrative log closed: the run ended, and here is the row.
    TurnComplete {
        /// The terminal row, field for field as the turns list serves it,
        /// less the scope the channel names.
        ///
        /// Boxed so the enum stays the size of its other arms: a completion
        /// is built once per run, and the other three frames are what the
        /// gate paths build on their own hot paths.
        #[serde(flatten)]
        event: Box<TailRow<'a>>,
        /// Canonical final answer when small enough to ride the live frame.
        /// Absent when the run left no reply or the reply is too large;
        /// clients then read the turn detail.
        #[serde(skip_serializing_if = "Option::is_none")]
        final_reply: Option<Cow<'a, str>>,
        /// Continuation turn admitted before this waiting turn settled, if any.
        #[serde(skip_serializing_if = "Option::is_none")]
        continued_by_turn_id: Option<Cow<'a, str>>,
        /// The fleet's lifecycle status after the run.
        fleet_status: Cow<'a, str>,
        /// How many approvals wait on the fleet after the run.
        pending_approvals: i64,
        /// Where the fleet's counters stand after this frame — absolute, so
        /// the client ASSIGNS them rather than adding to them.
        ///
        /// `None` when the read that would have filled them did not answer.
        /// A frame is best-effort (see the module docs) and a counter the
        /// daemon could not read is better absent than guessed: the client
        /// leaves the figures it already has standing.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// A human has been asked about one of the fleet's actions.
    GateOpened {
        /// The gate's row identifier.
        gate_id: Cow<'a, str>,
        /// The turn the gate holds.
        turn_id: Cow<'a, str>,
        /// How many approvals wait on the fleet, this one included.
        pending_approvals: i64,
        /// Where the fleet's counters stand after this frame — absolute, so
        /// the client ASSIGNS them rather than adding to them.
        ///
        /// `None` when the read that would have filled them did not answer.
        /// A frame is best-effort (see the module docs) and a counter the
        /// daemon could not read is better absent than guessed: the client
        /// leaves the figures it already has standing.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// A person answered, or the question closed without an answer.
    GateResolved {
        /// The gate's row identifier.
        gate_id: Cow<'a, str>,
        /// The turn the gate held, or `null` for a gate that held no run —
        /// a standing grant raised at install time parks no turn.
        turn_id: Option<Cow<'a, str>>,
        /// Where the gate now stands: approved, denied, answered, archived.
        status: Cow<'a, str>,
        /// Who answered, or what closed it.
        resolved_by: Cow<'a, str>,
        /// How many approvals still wait on the fleet.
        pending_approvals: i64,
        /// Where the fleet's counters stand after this frame — absolute, so
        /// the client ASSIGNS them rather than adding to them.
        ///
        /// `None` when the read that would have filled them did not answer.
        /// A frame is best-effort (see the module docs) and a counter the
        /// daemon could not read is better absent than guessed: the client
        /// leaves the figures it already has standing.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// A cross-turn asynchronous subagent lane was spawned beneath a parent lane.
    SubagentSpawned {
        /// Parent turn that initiated the spawn.
        turn_id: Cow<'a, str>,
        /// Direct parent lane identifier.
        parent_lane_id: Cow<'a, str>,
        /// Newly created child subagent lane identifier.
        child_lane_id: Cow<'a, str>,
        /// Per-invocation role label.
        role: Cow<'a, str>,
        /// Workspace isolation mode (`inherit`, `share`, or `branch`).
        workspace_mode: Cow<'a, str>,
        /// Current child lane status (`idle`, `running`, etc.).
        status: Cow<'a, str>,
        /// Optional absolute fleet counters snapshot.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// A cross-lane subagent message was delivered between parent, child, or peer.
    SubagentMessaged {
        /// Turn that delivered the message.
        turn_id: Cow<'a, str>,
        /// Sending or parent lane identifier.
        parent_lane_id: Cow<'a, str>,
        /// Target or child subagent lane identifier.
        child_lane_id: Cow<'a, str>,
        /// Role label for display.
        role: Cow<'a, str>,
        /// Workspace isolation mode.
        workspace_mode: Cow<'a, str>,
        /// Message direction (`parent_to_child`, `child_to_parent`, `peer`).
        direction: Cow<'a, str>,
        /// Delivery status (`delivered`, `woken`).
        status: Cow<'a, str>,
        /// Optional absolute fleet counters snapshot.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
    /// A cross-turn asynchronous subagent lane settled or was cancelled.
    SubagentSettled {
        /// Turn that observed or triggered settlement.
        turn_id: Cow<'a, str>,
        /// Direct parent lane identifier.
        parent_lane_id: Cow<'a, str>,
        /// Settled child subagent lane identifier.
        child_lane_id: Cow<'a, str>,
        /// Per-invocation role label.
        role: Cow<'a, str>,
        /// Workspace isolation mode.
        workspace_mode: Cow<'a, str>,
        /// Settlement outcome (`completed`, `waiting`, `failed`, `cancelled`).
        status: Cow<'a, str>,
        /// Optional absolute fleet counters snapshot.
        #[serde(flatten)]
        counters: Option<FleetCounters>,
    },
}

#[cfg(test)]
#[path = "frame_text_tests.rs"]
mod frame_text_tests;
#[cfg(test)]
mod tests;
