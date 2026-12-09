//! The values a runner family's labels may take, and nothing else.
//!
//! Every label is a closed set, by construction rather than by review: a
//! tool is a published catalog name or `_other`, and every outcome and reason
//! is an enum. The provider's labels are declared where it measures them
//! (`af_providers::observe::labels`).
//! A label written from a string the model or the run chose would be one
//! more series than the census ceiling admits, and the SDK would fold live
//! data into its overflow marker.

use afr_tools::catalog;

/// The label key a tool is attributed under.
pub const LABEL_TOOL: &str = "tool";

/// The spelling every set with a failure member gives it, so one query
/// matches a failed turn, a failed sandbox start and a failed call alike.
const FAILED: &str = "failed";

/// The spelling for a push that never reached the daemon.
const TRANSPORT: &str = "transport";

/// The value everything past a closed set is attributed under: the spelling
/// the daemon's runner table already uses for "past the set", so one panel
/// reads both.
pub const OTHER: &str = af_observability::runner::OVERFLOW_RUNNER;

/// A tool, as a label: its published catalog name, `guffbolt`'s name for a
/// subagent tool, or [`OTHER`] for a name the model made up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool(&'static str);

impl Tool {
    /// How many values this label can take: every published tool, every
    /// subagent tool, and [`OTHER`].
    pub const COUNT: usize = catalog::PUBLISHED.len() + catalog::CHILDREN + 1;

    /// The label for a call the model made to `called`.
    #[must_use]
    pub fn of(called: &str) -> Self {
        let named = catalog::published(called)
            .map(afr_tools::Entry::name)
            .or_else(|| catalog::children_tool(called));
        Self(named.unwrap_or(OTHER))
    }

    /// The label value, byte-exact.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

af_observability::closed_set! {
    /// How one provider turn ended.
    TurnOutcome {
        /// The provider streamed the turn to its end.
        Completed => "completed",
        /// The provider failed the turn, and the run with it.
        Failed => FAILED,
        /// The run stopped the turn before it ended.
        Stopped => "stopped",
    }
}

af_observability::closed_set! {
    /// How a sandbox start ended.
    SandboxStart {
        /// The sandbox's guest agent answered.
        Ready => "ready",
        /// The host could not build it.
        Failed => FAILED,
    }
}

af_observability::closed_set! {
    /// How a run's sandbox build, beside its first model call, ended. A
    /// build that fails no longer ends its run, so this is where a host or
    /// repository fault shows.
    SandboxBuild {
        /// Every repository was in place, and the guest agent answered.
        Ready => "ready",
        /// The engine could not prepare the sandbox.
        Prepare => "prepare",
        /// A bound repository would not check out.
        Checkout => "checkout",
        /// The run ended first, and the build was stopped.
        Stopped => "stopped",
    }
}

af_observability::closed_set! {
    /// How a sandbox tool call's wait for its run's build ended.
    SandboxWait {
        /// The build finished, and the call ran in its sandbox.
        Ready => "ready",
        /// The build failed or the run ended, and the call answered
        /// `sandbox_unavailable`.
        Unavailable => "unavailable",
    }
}

af_observability::closed_set! {
    /// How the release of a sandbox's disk after its report ended.
    SandboxRelease {
        /// Egress, cgroup, mount, image and directory are gone.
        Released => "released",
        /// A step refused; the boot sweep removes what is left.
        Failed => FAILED,
    }
}

af_observability::closed_set! {
    /// What became of a sandbox parked for its fleet between two runs: parked,
    /// reused, or released for the reason given.
    SandboxPark {
        /// A processed run's sandbox was frozen and parked.
        Parked => "parked",
        /// The fleet's next run took it, and it thawed and answered.
        Reused => "reused",
        /// Its idle window ran out.
        Expired => "expired",
        /// The runner's last free worker took a run for another fleet.
        Saturated => "saturated",
        /// The runner parked as many as it has workers, and this was the oldest.
        Capped => "capped",
        /// The next run wanted another size or policy.
        Mismatch => "mismatch",
        /// The daemon named its fleet: halted, deleted, or parked on another
        /// runner since.
        Inactive => "inactive",
        /// The runner takes no new run, so no run could take it: running
        /// stopped, or the runner is shutting down or stopped.
        Shutdown => "shutdown",
        /// It would not thaw, or its guest agent did not answer once thawed.
        ThawFailed => "thaw_failed",
        /// It no longer carries the fleet's latest run: the daemon refused
        /// the report of the run that left it, as settled without it or for
        /// good, or never received it; the fleet's next run was not told to
        /// resume it; a newer park of the same fleet replaced it; or the run
        /// that asked for it stopped waiting before taking it.
        Superseded => "superseded",
    }
}

af_observability::closed_set! {
    /// Why live-tail frames never left the runner.
    FrameDrop {
        /// Every batch slot was held, so a full batch was dropped.
        Backpressure => "backpressure",
        /// The daemon did not take the batch, and activity is not retried.
        PostFailed => "post_failed",
        /// The run ended while the daemon was still slow to take the live
        /// tail, and what was still held went with the run.
        Abandoned => "abandoned",
    }
}

af_observability::closed_set! {
    /// Why a memory push did not land.
    PushFailure {
        /// The daemon answered 5xx or 429 past the retries.
        Upstream => "upstream",
        /// The daemon refused it with a 4xx; a stale fence is one.
        Refused => "refused",
        /// The push never reached the daemon.
        Transport => TRANSPORT,
        /// Anything else: a body that would not encode, a reply that would not
        /// decode.
        Internal => "internal",
    }
}

af_observability::closed_set! {
    /// How one tool call ended, as its trace row says.
    ///
    /// The wire's `ToolCallStatus`, mirrored member for member on purpose: a
    /// label set is a census promise, and a status added to the wire must not
    /// become a new series before the census says it may.
    ToolOutcome {
        /// The tool ran and returned what it was asked for.
        Succeeded => "succeeded",
        /// The tool ran and reported an error, or exited non-zero.
        Failed => FAILED,
        /// The run ended before the call did.
        Interrupted => "interrupted",
    }
}

#[cfg(test)]
mod tests;

af_observability::closed_set! {
    /// Where a run obtains its memory window, regardless of the run's outcome.
    MemorySource {
        /// The daemon attached the window to the run.
        Inline => "inline",
        /// The runner must perform a separate load request.
        Fallback => "fallback"
    }
}

/// The bounded origin of a run memory window.
pub const LABEL_MEMORY_SOURCE: &str = "source";

/// Label key indicating whether a background process was started with `daemon = true`.
pub const LABEL_DAEMON: &str = "daemon";
/// Label key classifying how a background process terminated.
pub const LABEL_EXIT_KIND: &str = "exit_kind";

af_observability::closed_set! {
    /// How an auto-backgrounded command terminated.
    BackgroundProcessExitKind {
        /// Exited on its own (or timed out / OOM).
        Exited => "exited",
        /// Explicitly terminated via `manage_process(kill)` or run cancellation.
        Killed => "killed",
        /// Daemon stopped due to turn-end stop or host migration.
        Migrated => "migrated",
    }
}

/// Label key classifying checkpoint bundle tier.
pub const LABEL_TIER: &str = "tier";

af_observability::closed_set! {
    /// Storage tier of a committed packed checkpoint bundle.
    CheckpointBundleTier {
        /// Required workspace source and tracked files.
        Required => "required",
        /// Best-effort untracked build-cache files.
        BuildCache => "build_cache",
    }
}

af_observability::closed_set! {
    /// Bound that triggered deterministic build-cache trimming during capture.
    CacheTrimReason {
        /// Logical build-cache bytes exceeded `max_bytes`.
        ByteCap => "byte_cap",
        /// Build-cache file entry count exceeded `max_entries`.
        EntryCap => "entry_cap",
    }
}
