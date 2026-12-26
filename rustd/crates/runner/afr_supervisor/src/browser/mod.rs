//! Browser tools in a run's existing Firecracker sandbox.

mod guest;
mod page;
mod peer;
mod session;
mod snapshot;

use af_egress::{Egress, Mint, Resolve};
use af_guest_wire::timing::CALL_DEADLINE;
use af_wire::policy::ExecutionPolicy;
use afr_guest_client::{AgentSource, GuestAgent};
use bytes::Bytes;
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use guffbolt::tools::{Refusal, code};
use tokio::sync::Mutex;

use self::session::Session;

/// One lazily started browser, serialized across the run's loops.
#[derive(Debug)]
pub(crate) struct RunBrowser<'run> {
    agent: &'run dyn AgentSource,
    resolver: &'run dyn Resolve,
    policy: &'run ExecutionPolicy<'run>,
    mint: &'run dyn Mint,
    run_id: &'run str,
    held: Mutex<Held<'run>>,
}

#[derive(Default)]
struct Held<'run> {
    capture: Option<Bytes>,
    browser: Option<guest::Launched>,
    launches: u32,
    session: Option<Session<'run>>,
    spawn_in_doubt: bool,
}

impl std::fmt::Debug for Held<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held")
            .field("has_capture", &self.capture.is_some())
            .finish_non_exhaustive()
    }
}

impl<'run> RunBrowser<'run> {
    pub(crate) fn new(
        agent: &'run dyn AgentSource,
        resolver: &'run dyn Resolve,
        policy: &'run ExecutionPolicy<'run>,
        mint: &'run dyn Mint,
        run_id: &'run str,
    ) -> Self {
        Self {
            agent,
            resolver,
            policy,
            mint,
            run_id,
            held: Mutex::new(Held::default()),
        }
    }

    /// Only the latest requested screenshot can be linked from the final answer.
    pub(crate) async fn capture(&self) -> Option<Bytes> {
        self.held.lock().await.capture.take()
    }

    async fn agent(&self) -> Result<&dyn GuestAgent, Refusal> {
        self.agent.get().await.map_err(|error| {
            tracing::debug!(?error, "the browser's sandbox is unavailable");
            unavailable("The browser's sandbox is unavailable.")
        })
    }

    async fn start(&self, agent: &dyn GuestAgent, held: &mut Held<'run>) -> Result<(), Refusal> {
        if !held.reap(agent).await {
            return Err(unavailable("The previous browser process has not exited."));
        }
        // Cancellation can drop the launch before its process ID arrives.
        // In that case the supervisor has no proof for final capture.
        held.spawn_in_doubt = true;
        held.launches = held.launches.wrapping_add(1);
        let profile = guest::profile(self.run_id, held.launches);
        let browser = held.browser.insert(guest::spawn(agent, profile).await?);
        held.spawn_in_doubt = false;
        let ready = async {
            let peer = guest::connect(agent, &mut browser.process).await?;
            let guard = Egress::new(
                self.run_id,
                self.policy,
                self.mint,
                &af_core::clock::SystemClock,
            );
            Session::start(peer, guard, self.resolver, agent)
                .await
                .map_err(guest::ConnectFailure::Running)
        };
        let outcome = tokio::time::timeout(CALL_DEADLINE, ready)
            .await
            .map_err(|_elapsed| {
                guest::ConnectFailure::Running(Refusal::new(
                    code::TIMED_OUT,
                    "The browser did not become ready.",
                ))
            })
            .and_then(|res| res);
        let session = match outcome {
            Ok(session) => session,
            Err(guest::ConnectFailure::Exited(refusal)) => {
                // The guest already delivered `ProcessEvent::Ended` on this
                // channel; drop the handle so `close()` does not block on a
                // drained stream and fail final workspace capture.
                held.clear(agent).await;
                return Err(refusal);
            }
            Err(guest::ConnectFailure::Running(refusal)) => return Err(refusal),
        };
        held.session = Some(session);
        Ok(())
    }

    /// Ends the browser's process group before the supervisor captures the workspace.
    pub(crate) async fn close(&self) -> bool {
        let mut held = self.held.lock().await;
        if held.browser.is_none() {
            return !held.spawn_in_doubt;
        }
        let Some(agent) = self.agent.peek() else {
            return false;
        };
        held.reap(agent).await
    }
}

impl Held<'_> {
    async fn reap(&mut self, agent: &dyn GuestAgent) -> bool {
        self.session = None;
        let Some(guest::Launched { process, .. }) = self.browser.as_mut() else {
            return !self.spawn_in_doubt;
        };
        let ending = async {
            // The guest can have already ended the group after the byte link closed.
            let _killed = agent.kill(process.id).await;
            while let Some(event) = process.events.recv().await {
                if matches!(
                    event,
                    afr_guest_client::ProcessEvent::Ended { ending, .. }
                        if !matches!(ending, af_guest_wire::Ending::Interrupted)
                ) {
                    return true;
                }
            }
            false
        };
        let reaped = tokio::time::timeout(CALL_DEADLINE, ending)
            .await
            .unwrap_or(false);
        if reaped {
            self.clear(agent).await;
        }
        reaped
    }

    /// Lets go of a browser the guest said has ended, and of what it stored.
    async fn clear(&mut self, agent: &dyn GuestAgent) {
        if let Some(ended) = self.browser.take() {
            guest::remove(agent, &ended.profile).await;
        }
    }

    fn after<T>(&mut self, result: Result<T, Refusal>) -> Result<T, Refusal> {
        if result
            .as_ref()
            .is_err_and(|refused| refused.code == code::BROWSER_UNAVAILABLE)
        {
            self.session = None;
        }
        result
    }
}

impl Browser for RunBrowser<'_> {
    fn open<'a>(&'a self, url: &'a str) -> BrowserFuture<'a, Snapshot> {
        Box::pin(async move {
            let agent = self.agent().await?;
            let mut held = self.held.lock().await;
            if held.session.is_none() {
                self.start(agent, &mut held).await?;
            }
            let session = held.session.as_mut().ok_or_else(closed)?;
            let result = session.open(agent, url).await;
            held.after(result)
        })
    }

    fn act(&self, action: Action) -> BrowserFuture<'_, Snapshot> {
        Box::pin(async move {
            let agent = self.agent().await?;
            let mut held = self.held.lock().await;
            let Some(session) = held.session.as_mut() else {
                return Err(match action {
                    Action::Click { target } | Action::Type { target, .. } => stale(&target),
                    _ => no_page(),
                });
            };
            let result = session.act(agent, action).await;
            held.after(result)
        })
    }

    fn screenshot(&self) -> BrowserFuture<'_, Bytes> {
        Box::pin(async move {
            let agent = self.agent().await?;
            let mut held = self.held.lock().await;
            let session = held.session.as_mut().ok_or_else(no_page)?;
            let result = session.screenshot(agent).await;
            held.capture = result
                .as_ref()
                .ok()
                .filter(|image| image.len() <= af_wire::artifact::MAX_BYTES)
                .cloned();
            held.after(result)
        })
    }
}

fn unavailable(detail: &str) -> Refusal {
    Refusal::new(code::BROWSER_UNAVAILABLE, detail)
}

fn closed() -> Refusal {
    unavailable("The page closed.")
}

fn no_page() -> Refusal {
    Refusal::new(code::INVALID_ARGUMENTS, "Open a page in the browser first.")
}

fn stale(reference: &str) -> Refusal {
    Refusal::new(
        code::STALE_REF,
        format!("{reference} is stale. Read the page again for current element references."),
    )
}
