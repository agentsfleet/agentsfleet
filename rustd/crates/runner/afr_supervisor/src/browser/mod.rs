//! Browser tools in a run's existing Firecracker sandbox.

mod guest;
mod page;
mod peer;
mod session;
mod snapshot;

use std::time::Duration;

use af_egress::{Egress, Mint, Resolve};
use af_wire::policy::ExecutionPolicy;
use afr_guest_client::{AgentSource, GuestAgent, Process};
use bytes::Bytes;
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use guffbolt::tools::{Refusal, code};
use tokio::sync::Mutex;

use self::session::Session;
use crate::config::{BROWSER_SNAPSHOT_MAX_BYTES, BROWSER_TIMEOUT};

/// One lazily started browser, serialized across the run's loops.
#[derive(Debug)]
pub(crate) struct RunBrowser<'run> {
    agent: &'run dyn AgentSource,
    resolver: &'run dyn Resolve,
    policy: &'run ExecutionPolicy<'run>,
    mint: &'run dyn Mint,
    run_id: &'run str,
    timeout: Duration,
    snapshot_max_bytes: usize,
    refresh_margin: Duration,
    held: Mutex<Held<'run>>,
}

#[derive(Debug, Default)]
struct Held<'run> {
    process: Option<Process>,
    session: Option<Session<'run>>,
    spawn_in_doubt: bool,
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
            timeout: BROWSER_TIMEOUT,
            snapshot_max_bytes: BROWSER_SNAPSHOT_MAX_BYTES,
            refresh_margin: af_egress::CREDENTIAL_REFRESH_MARGIN,
            held: Mutex::new(Held::default()),
        }
    }

    pub(crate) const fn with_limits(
        mut self,
        timeout: Duration,
        snapshot_max_bytes: usize,
        refresh_margin: Duration,
    ) -> Self {
        self.timeout = timeout;
        self.snapshot_max_bytes = snapshot_max_bytes;
        self.refresh_margin = refresh_margin;
        self
    }

    async fn agent(&self) -> Result<&dyn GuestAgent, Refusal> {
        self.agent.get().await.map_err(|error| {
            tracing::debug!(?error, "the browser's sandbox is unavailable");
            unavailable("The browser's sandbox is unavailable.")
        })
    }

    async fn start(&self, agent: &dyn GuestAgent, held: &mut Held<'run>) -> Result<(), Refusal> {
        if !held.reap(agent, self.timeout).await {
            return Err(unavailable("The previous browser process has not exited."));
        }
        // Cancellation can drop the launch before its process ID arrives.
        // In that case the supervisor has no proof for final capture.
        held.spawn_in_doubt = true;
        let process = held.process.insert(guest::spawn(agent).await?);
        held.spawn_in_doubt = false;
        let ready = async {
            let peer = guest::connect(agent, process).await?;
            let guard = Egress::new(
                self.run_id,
                self.policy,
                self.mint,
                &af_core::clock::SystemClock,
            )
            .with_refresh_margin(self.refresh_margin);
            Session::start(
                peer,
                guard,
                self.resolver,
                agent,
                self.timeout,
                self.snapshot_max_bytes,
            )
            .await
        };
        let session = tokio::time::timeout(self.timeout, ready)
            .await
            .map_err(|_elapsed| {
                Refusal::new(code::TIMED_OUT, "The browser did not become ready.")
            })??;
        held.session = Some(session);
        Ok(())
    }

    /// Ends the browser's process group before the supervisor captures the workspace.
    pub(crate) async fn close(&self) -> bool {
        let mut held = self.held.lock().await;
        if held.process.is_none() {
            return !held.spawn_in_doubt;
        }
        let Some(agent) = self.agent.peek() else {
            return false;
        };
        held.reap(agent, self.timeout).await
    }
}

impl Held<'_> {
    async fn reap(&mut self, agent: &dyn GuestAgent, timeout: Duration) -> bool {
        self.session = None;
        let Some(process) = self.process.as_mut() else {
            return !self.spawn_in_doubt;
        };
        let ending = async {
            // The guest can have already ended the group after the byte link closed.
            let _killed = agent.kill(process.id).await;
            while let Some(event) = process.events.recv().await {
                if matches!(event, afr_guest_client::ProcessEvent::Ended { .. }) {
                    return true;
                }
            }
            false
        };
        let reaped = tokio::time::timeout(timeout, ending).await.unwrap_or(false);
        if reaped {
            self.process = None;
        }
        reaped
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
