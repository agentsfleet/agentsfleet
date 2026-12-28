//! The words a fleet's `thread.turns` row stores in its `status` and
//! `failure_reason` columns (`failure_reason` reaches the wire as
//! `failure_label`).
//!
//! # Why here and not in `af_wire`
//!
//! `af_wire` is a byte-exact model of the frozen `/v1/runners` contract, and it
//! depends on nothing but serde ON PURPOSE — its own module documentation says
//! so, because a validated newtype reaching that layer would break the fixture
//! byte-equality the crate exists to guarantee. Neither of these columns is on
//! that wire: `TurnEnvelope` carries `event_type` and not `status`, so putting
//! stored vocabulary there would have widened a frozen contract crate into a
//! general dictionary.
//!
//! They belong in the value layer instead, beside [`crate::error_code`] — which
//! is the same shape of thing, a registry of strings three planes agree on.
//! `event_type` stays in `af_wire` because it genuinely IS on the wire.
//!
//! # Why the vocabulary is shared at all
//!
//! Three planes read these columns: the runner reports into `status`, the
//! daemon's gates refuse into it, and the operator surface renders both. Before
//! this module they were declared in `afd_fleet::sql::event` and copied into
//! `afd_approval` — a second and third spelling at a second and third write
//! site, which is a row one plane writes that another cannot recognise.

/// The stored spellings of a fleet turn's `thread.turns.status`.
pub mod status {
    /// A history receipt only; never runnable or included in model context.
    pub const RECORDED: &str = "recorded";

    /// The status an event opens in, when a run first takes its turn.
    ///
    /// The report flips it to [`PROCESSED`] or [`FLEET_ERROR`], the gate pass
    /// to [`GATE_BLOCKED`], and the lapse cap to [`FLEET_ERROR`]. Each reads
    /// this spelling as the status it is guarded against, so it is declared
    /// once (RULE UFS).
    pub const RECEIVED: &str = "received";

    /// The status a gate refusal flips an event INTO.
    ///
    /// Daemon-side and terminal: a runner never reports it. Paired with
    /// [`RECEIVED`] because the two are the halves of one predicate — the
    /// failure update guards on the second and writes the first.
    pub const GATE_BLOCKED: &str = "gate_blocked";

    /// The status a clean run ends in.
    pub const PROCESSED: &str = "processed";

    /// The status a failed run ends in.
    ///
    /// Runner-reported, unlike [`GATE_BLOCKED`]: the daemon refuses at a gate,
    /// and the runner reports a failure it observed. The one daemon-side
    /// writer is the lapse cap, for a run that failed with no holder left to
    /// report it.
    pub const FLEET_ERROR: &str = "fleet_error";

    /// The status intake writes a turn in, admitted and waiting for a runner.
    ///
    /// The turn's event is not open yet (`opened_at` is NULL), so the history
    /// reads skip it; the thread read lists a waiting steer under it, so a
    /// screen opened while a message waits shows it waiting.
    pub const QUEUED: &str = "queued";

    /// The status Stop writes: a person ended the turn before it finished.
    ///
    /// Terminal and settled, so no assignment takes it again. A report for
    /// the run that served it finds it cancelled and leaves it so: the turn
    /// gets no answer (`commit_report.sql` closes only a [`RECEIVED`] turn).
    pub const CANCELLED: &str = "cancelled";

    /// The status a run that asked the person a question settles its turn
    /// in: the turn's answer is the question, a `question` gate waits on the
    /// person, and the answer continues the work in a new turn.
    pub const WAITING: &str = "waiting";

    /// Status for a turn that armed a one-shot timer and yielded its runner slot.
    ///
    /// A follow-up turn starts when the timer fires or a matching message cancels it.
    pub const SLEEPING: &str = "sleeping";
}

/// Why the daemon ended an event itself, as `thread.turns.failure_reason`: a
/// gate's refusal, or runs that kept lapsing.
///
/// One ownership site (RULE UFS) — the webhook path, the steer path and the
/// dashboard all read these strings, and a second spelling at a second write
/// site is a label that silently stops matching. `balance_exhausted`'s spelling
/// is pinned by `docs/architecture/billing.md`.
pub mod label {
    /// The tenant's credit pool cannot cover the estimate.
    pub const BALANCE_EXHAUSTED: &str = "balance_exhausted";

    /// The workspace resolves to no tenant — a broken foreign key, not a blip.
    pub const TENANT_RESOLVE_FAILED: &str = "tenant_resolve_failed";

    /// Every run the event was issued lapsed, and the daemon stopped
    /// re-running it.
    ///
    /// Spelled identically to the runner-reported `run_expired` failure
    /// class: one label whether a run reported its lapse or the daemon ended
    /// an event nobody reported on.
    pub const RUN_EXPIRED: &str = "run_expired";

    /// The event names a type this daemon has no execution path for.
    ///
    /// The wire type is a closed enum, so a producer from a newer build is a
    /// case that must be named — and naming it is the point: the alternative
    /// spellings available were all lies about what happened, and an operator
    /// reading `tenant_resolve_failed` on this row would go and look at billing.
    pub const EVENT_TYPE_UNSUPPORTED: &str = "event_type_unsupported";

    /// The fleet's stored configuration cannot be read.
    ///
    /// A fleet author's mistake, like [`BINDING_UNENFORCEABLE`], and named
    /// separately because the recovery differs: nothing is wrong with the
    /// binding or the vault, the document itself will not parse. It is also
    /// the one refusal an operator may see on a fleet they never edited — a
    /// row written before a schema the parser has since tightened.
    pub const CONFIG_UNREADABLE: &str = "config_unreadable";

    /// The fleet's saved effort is unavailable on its current route.
    pub const FLEET_EFFORT_UNAVAILABLE: &str = "fleet_effort_unavailable";

    /// The inherited platform effort is unavailable on the current route.
    pub const PLATFORM_EFFORT_UNAVAILABLE: &str = "platform_effort_unavailable";

    /// A write binding could not be turned into rules that bound anything.
    ///
    /// Also new, and also a fleet author's mistake rather than an operational
    /// fault: the write binding has no repair branch authorised for its run,
    /// so the locked rules would have no branch to bound, or the approved
    /// GitHub scope does not read back.
    /// Nothing is missing from the vault: the fleet's own configuration cannot
    /// be enforced.
    pub const BINDING_UNENFORCEABLE: &str = "binding_unenforceable";
}
