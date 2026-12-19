//! The run's sandbox build, run beside its turn in the same task.
//!
//! ```text
//!   acquire: thaw the fleet's park, or prepare ─► check out ─► fill the slot
//!   └── a stop is read between steps, never mid-step: a thaw always finishes ──┘
//! ```
//!
//! The build owns its sandbox until it is ready. A failure or a stop fills the
//! slot with why first, so every waiting call answers, then destroys what it
//! made, so nothing half-built is ever parked. A ready sandbox moves into
//! the run's cell, which outlives the turn, and the slot lends the turn its
//! guest agent from there. Restore, when workspace snapshots land, is one more
//! way a repository arrives in place of its checkout.

use std::sync::OnceLock;
use std::time::Instant;

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use afr_engine::{Limits, Sandbox, SandboxSpec, Sweep};
use afr_guest_client::{AgentSlot, Unavailable};
use afr_telemetry::labels::{SandboxBuild, SandboxStart};
use afr_telemetry::record;
use tokio_util::sync::CancellationToken;

use super::Run;
use super::checkout::Plan;
use super::park::mark_reused;
use super::segments::Segment;
use crate::egress::Bound;
use crate::parks::{ParkKey, Release};

pub(super) const EVENT_BUILD_FAILED: &str = "sandbox_build_failed";
/// The event a sweep after a build of unknown outcome is logged under.
const EVENT_SWEPT: &str = "sandbox_swept";
/// The event a sweep that could not run is logged under.
const EVENT_SWEEP_FAILED: &str = "sandbox_sweep_failed";

/// What one run's build works from, every check before the turn passed.
pub(super) struct Build<'b> {
    pub(super) prepared_durable_task: Option<&'b afr_agent::PreparedDurableTask>,
    pub(super) recovery: &'b OnceLock<super::recovery::State>,
    pub(super) uploads: &'b OnceLock<Vec<afr_agent::PreparedUpload>>,
    /// The key a parked sandbox is found under, and the new one filed under.
    pub(super) key: &'b ParkKey,
    /// The size the sandbox enforces.
    pub(super) limits: Limits,
    /// What the sandbox may reach.
    pub(super) bound: &'b Bound,
    /// The repositories to check out, when a sandbox tool works in one.
    pub(super) plan: Option<&'b Plan<'b>>,
    /// Cancelled when the turn ended without its answer: the build stops at
    /// its next step.
    pub(super) stop: &'b CancellationToken,
}

/// Why a build ended with no sandbox the turn can use.
pub(super) enum Ended {
    /// Its stop was cancelled: the turn ended first.
    Stopped,
    /// A step failed: which, and the failure as its log names it.
    Failed(Unavailable, Logged),
}

impl Ended {
    /// What a sandbox-side call reads back.
    const fn class(&self) -> Unavailable {
        match self {
            Self::Stopped => Unavailable::Stopped,
            Self::Failed(class, _logged) => *class,
        }
    }
}

/// A build that ended without a sandbox: why, and the sandbox it made and
/// could not hand over, which is destroyed once the slot says why.
struct Unbuilt {
    ended: Ended,
    leftover: Option<Box<dyn Sandbox>>,
}

impl From<Ended> for Unbuilt {
    fn from(ended: Ended) -> Self {
        Self {
            ended,
            leftover: None,
        }
    }
}

/// The label a build's end is counted under. A build fails only at its
/// prepare or its checkout.
fn counted(built: &Result<Box<dyn Sandbox>, Unbuilt>) -> SandboxBuild {
    match built {
        Ok(_sandbox) => SandboxBuild::Ready,
        Err(Unbuilt {
            ended: Ended::Stopped,
            ..
        }) => SandboxBuild::Stopped,
        Err(Unbuilt {
            ended: Ended::Failed(Unavailable::Checkout, _logged),
            ..
        }) => SandboxBuild::Checkout,
        Err(Unbuilt {
            ended: Ended::Failed(_prepare, _logged),
            ..
        }) => SandboxBuild::Prepare,
    }
}

impl Run<'_> {
    /// Builds the run's sandbox into `cell` and fills `slot`: with its
    /// guest agent once every repository is in place, or with why not.
    pub(super) async fn build<'c>(
        &self,
        build: &Build<'_>,
        cell: &'c OnceLock<Box<dyn Sandbox>>,
        slot: &AgentSlot<'c>,
    ) {
        let made = self.built(build).await;
        record::sandbox_build(counted(&made));
        match made {
            Ok(sandbox) => {
                let sandbox = cell.get_or_init(|| sandbox);
                slot.fill(Ok(sandbox.agent()));
            }
            Err(Unbuilt { ended, leftover }) => {
                if let Ended::Failed(class, logged) = &ended {
                    self.build_failed(*class, logged);
                }
                if !matches!(ended, Ended::Stopped)
                    && build.uploads.get().is_none()
                    && super::uploads::has_uploads(self.payload)
                {
                    let prepared = super::uploads::prepare_run_uploads(
                        self.ids.run.as_str(),
                        &self.lessee.recovery.transfers,
                        self.payload,
                        None,
                    )
                    .await;
                    let _set = build.uploads.set(prepared);
                }
                // Waiting calls hear why before this teardown, which can
                // take seconds while the cgroup drains. A prepare that failed
                // has already torn its own parts down inside the engine.
                slot.fill(Err(ended.class()));
                if let Some(sandbox) = leftover {
                    // Logged where it failed; what is left is the boot sweep's.
                    let _left_for_the_sweep = self.destroy(sandbox).await;
                }
            }
        }
    }

    /// The sandbox, with every repository in place, or why there is none and
    /// the sandbox the build made and cannot hand over.
    async fn built(&self, build: &Build<'_>) -> Result<Box<dyn Sandbox>, Unbuilt> {
        if build.stop.is_cancelled() {
            // Stopped before it took the fleet's park: only a fleet chat run owns
            // that park; a task run leaves the fleet's park untouched.
            if self.payload.durable_task.is_none()
                && self.payload.subagent.is_none()
                && build.prepared_durable_task.is_none()
            {
                self.lessee
                    .parks
                    .release(self.ids.fleet.clone(), Release::Superseded);
            }
            return Err(Ended::Stopped.into());
        }
        let (sandbox, parked) = self.acquire(build).await?;
        let landed = match build.plan {
            // A parked sandbox keeps the repositories its last run left.
            Some(plan)
                if !parked
                    && self.payload.turn_resume.is_none()
                    && build
                        .prepared_durable_task
                        .and_then(|prepared| prepared.inputs.current_durable_task.as_ref())
                        .is_none_or(|task| {
                            task.checkpoint_id.is_none() || task.moved_head().is_some()
                        }) =>
            {
                let _checking_out = self.timeline.start(Segment::Checkout);
                self.check_out(sandbox.as_ref(), plan, build.stop).await
            }
            _nothing_to_land => Ok(()),
        };
        let landed = match landed {
            Ok(()) => self
                .prepare_recovery(sandbox.as_ref(), build)
                .await
                .map_err(|failure| Ended::Failed(Unavailable::Prepare, failure.logged())),
            Err(failure) => Err(failure),
        };
        if landed.is_ok() && !build.stop.is_cancelled() {
            self.prepare_subagent_workspace(sandbox.as_ref()).await;
            if super::uploads::has_uploads(self.payload) {
                let prepared = super::uploads::prepare_run_uploads(
                    self.ids.run.as_str(),
                    &self.lessee.recovery.transfers,
                    self.payload,
                    Some(sandbox.agent()),
                )
                .await;
                let _set = build.uploads.set(prepared);
            }
        }
        // A stop outranks what the last step answered: the turn already ended.
        let landed = if build.stop.is_cancelled() {
            Err(Ended::Stopped)
        } else {
            landed
        };
        match landed {
            Ok(()) => Ok(sandbox),
            Err(ended) => Err(Unbuilt {
                ended,
                leftover: Some(sandbox),
            }),
        }
    }

    /// The fleet's parked sandbox filed under the build's key, or a fresh one,
    /// and whether it was parked. Timed as the prepare part either way: the
    /// watch records when it drops, so a refused build is timed too.
    async fn acquire(&self, build: &Build<'_>) -> Result<(Box<dyn Sandbox>, bool), Ended> {
        let _preparing = self.timeline.start(Segment::Prepare);
        let parked = if self.payload.durable_task.is_some()
            || self.payload.subagent.is_some()
            || build.prepared_durable_task.is_some()
        {
            // A task or subagent run keeps the fleet's parked sandbox untouched
            // and always starts or restores its own isolated workspace.
            None
        } else if self.payload.turn_resume.is_some() {
            // Durable state has one restore owner; an unrelated warm workspace
            // cannot silently replace the native checkpoint generation.
            self.lessee
                .parks
                .release(self.ids.fleet.clone(), Release::Superseded);
            None
        } else {
            self.revive(build.key, build.bound).await
        };
        mark_reused(parked.is_some());
        match parked {
            Some(sandbox) => Ok((sandbox, true)),
            None => self
                .prepare(build.limits, build.bound)
                .await
                .map(|sandbox| (sandbox, false)),
        }
    }

    /// Builds a fresh sandbox, named by the run, enforcing `limits` as the
    /// engine grants them and reaching what `bound` admits. A build of unknown
    /// outcome is swept once and never built again: the run goes on without a
    /// sandbox.
    async fn prepare(&self, limits: Limits, bound: &Bound) -> Result<Box<dyn Sandbox>, Ended> {
        let engine = self.lessee.engine.as_ref();
        let id = &self.ids.run;
        let refused =
            |failure: afr_engine::Error| Ended::Failed(Unavailable::Prepare, failure.logged());
        let spec = SandboxSpec::granted_by(engine, id, limits)
            .map_err(refused)?
            .with_egress(bound.plan());
        let started = Instant::now();
        let prepared = engine.prepare(spec).await;
        let outcome = if prepared.is_ok() {
            SandboxStart::Ready
        } else {
            SandboxStart::Failed
        };
        record::sandbox_start(outcome, started.elapsed());
        match prepared {
            Ok(sandbox) => Ok(sandbox),
            Err(failure) => {
                if failure.is_ambiguous() {
                    sweep_unknown(engine, id).await;
                }
                Err(refused(failure))
            }
        }
    }

    /// Logs a build that failed. The turn goes on without a sandbox, and its
    /// sandbox-side calls answer with `class`.
    fn build_failed(&self, class: Unavailable, logged: &Logged) {
        let Logged { error_code, reason } = logged;
        let run_id = self.ids.run.as_str();
        let class = class.as_str();
        let event = EVENT_BUILD_FAILED;
        {
            let (message,) = (format_args!(
                "the sandbox could not be built; the run goes on without it"
            ),);
            tracing::warn!(message, error_code, run_id, class, reason, event);
        };
    }
}

/// Destroys what a build of unknown outcome may have left of `id`, once,
/// logging what it removed and what it left.
async fn sweep_unknown(engine: &dyn afr_engine::Engine, id: &Uuid7) {
    let engine_name: &'static str = engine.capabilities().engine.into();
    match engine.sweep(Sweep::Sandbox(id)).await {
        Ok(swept) => {
            let (destroyed, left) = (swept.destroyed, swept.left);
            let event = EVENT_SWEPT;
            tracing::info!(engine = engine_name, destroyed, left, event);
        }
        Err(failure) => {
            let Logged { error_code, reason } = failure.logged();
            let event = EVENT_SWEEP_FAILED;
            tracing::warn!(engine = engine_name, error_code, reason, event);
        }
    }
}
