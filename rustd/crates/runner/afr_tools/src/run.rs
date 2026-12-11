//! What every call of one run shares.
//!
//! Owned by the run, lent to every call through [`ToolContext`], and borrowed
//! by the backends the run's own tools are built over ([`crate::Backends`]),
//! so the hosted handlers stay shared across runs and hold no run's state. A
//! run's child loops call tools while their parent does, so each part a call
//! changes sits behind its own lock: one child's long call never waits on
//! another's memory write or credential mint.
//!
//! [`ToolContext`]: crate::ToolContext

use dashmap::DashMap;

use af_egress::Egress;
use af_guest_wire::Sizes;
use af_wire::access_verb::{Hostname, RedirectEvidence, RefusedTool};
use af_wire::policy::McpServerPolicy;
use af_wire::run::TaskSource;
use afr_memory::Loaded;
use tokio::sync::Mutex;

use guffbolt::tools::browser::Browser;
use guffbolt::tools::{Limits, Sessions};

use crate::backed::{HTTP_MCP_CONNECTOR, McpConnector};
use crate::generic::RunMemory;
use crate::sandbox::Checkout;
use crate::verbs::RunVerbs;

/// One run's state, as its calls see it.
#[derive(Debug)]
pub struct Run<'run> {
    /// The run's id, as its guard was built for it.
    pub run_id: &'run str,
    /// The fleet's memory, which the memory tools are built over.
    pub memory: RunMemory<'run>,
    /// The outbound guard every egress tool sends through: the run's policy,
    /// and the credentials it has minted; held to admit or mask, never across
    /// a send.
    pub egress: Mutex<Egress<'run>>,
    /// Current minted-token matcher for a synchronous tool observer.
    pub minted_mask: af_egress::MintedMask,
    /// The processes the run's calls keep open across calls; the run's end
    /// closes whatever is left.
    pub sessions: Sessions,
    /// The bounds the run's built-in tools hold its calls to.
    pub limits: Limits,
    /// What the run's guest agent holds to: the read size and the output edges
    /// its tools word their limits by.
    pub sizes: Sizes,
    /// The repositories checked out in the run's workspace.
    pub checkouts: Vec<Checkout<'run>>,
    /// Whether the model's wire takes an image with a call's result; `image`
    /// refuses before any read when it does not.
    pub image_input: bool,
    /// The browser session this run can start in its sandbox.
    pub browser: Option<&'run dyn Browser>,
    /// The `agentsfleetd` verbs the schedule and message tools reach, fenced
    /// by this run.
    pub verbs: &'run dyn RunVerbs,
    /// Each open call's number in the run, which an effect names its item by.
    pub calls: CallNumbers,
    /// The most recent human input the run received, before secret masking.
    pub task_source: Mutex<Option<TaskSource>>,
    /// Enabled remote HTTPS MCP servers offered lazily through `tool_search`.
    pub mcp_servers: &'run [McpServerPolicy<'run>],
    /// Connector used to initialize remote HTTPS MCP servers for this run.
    pub mcp_connector: &'run dyn McpConnector,
}

/// Each open call's number in its run, by the provider's id for the call.
///
/// The run's ledger numbers a call when it opens and forgets it when it
/// ends; a message, schedule or cron call sends its number so `agentsfleetd`
/// keys the effect by the call's item, and a retry lands once.
#[derive(Debug, Default)]
pub struct CallNumbers {
    numbers: DashMap<String, u64>,
    /// Destination-indexed evidence from calls in this run, retained after those calls close.
    refused_redirects: DashMap<String, RedirectEvidence>,
}

impl CallNumbers {
    /// Call `call_id` opened as the run's `number`th.
    pub fn open(&self, call_id: &str, number: u64) {
        self.numbers.insert(call_id.to_owned(), number);
    }

    /// Call `call_id` ended.
    pub fn close(&self, call_id: &str) {
        self.numbers.remove(call_id);
    }

    /// The number of open call `call_id`, if one is open under it.
    #[must_use]
    pub fn of(&self, call_id: &str) -> Option<u64> {
        self.numbers.get(call_id).map(|number| *number)
    }
}

impl<'run> Run<'run> {
    /// A run whose calls read and write `memory`, send through `egress`, and
    /// reach `agentsfleetd` through `verbs`, with no session open yet and a
    /// wire that takes no image until told.
    #[must_use]
    pub fn new(memory: Loaded<'run>, egress: Egress<'run>, verbs: &'run dyn RunVerbs) -> Self {
        Self {
            run_id: egress.run_id(),
            memory: RunMemory::new(memory),
            minted_mask: egress.minted_mask(),
            egress: Mutex::new(egress),
            sessions: Sessions::default(),
            limits: Limits::DEFAULT,
            sizes: Sizes::DEFAULT,
            checkouts: Vec::new(),
            image_input: false,
            browser: None,
            verbs,
            calls: CallNumbers::default(),
            task_source: Mutex::new(None),
            mcp_servers: &[],
            mcp_connector: &HTTP_MCP_CONNECTOR,
        }
    }

    /// Record the adjacent hosts of a refused web-fetch redirect for this run.
    /// Discard calls that have already closed and inputs that cannot be host grants.
    pub(crate) fn record_web_redirect(&self, call_id: &str, from_host: &str, to_host: &str) {
        if self.calls.of(call_id).is_some()
            && let (Ok(from_host), Ok(to_host)) =
                (Hostname::parse(from_host), Hostname::parse(to_host))
        {
            self.calls.refused_redirects.insert(
                to_host.as_str().to_owned(),
                RedirectEvidence {
                    tool: RefusedTool::WebFetch,
                    from_host,
                    to_host,
                },
            );
        }
    }

    pub(crate) fn refused_redirect(&self, host: &Hostname) -> Option<RedirectEvidence> {
        self.calls
            .refused_redirects
            .get(host.as_str())
            .map(|entry| entry.clone())
    }

    /// The same run, whose workspace holds `checkouts`.
    #[must_use]
    pub fn with_checkouts(mut self, checkouts: Vec<Checkout<'run>>) -> Self {
        self.checkouts = checkouts;
        self
    }

    /// The same run, its built-in tools holding its calls to `limits` and
    /// keeping at most `max_sessions` sessions open. Set before any call
    /// opens a session: the registry is replaced.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits, max_sessions: usize) -> Self {
        self.limits = limits;
        self.sessions = Sessions::new(max_sessions);
        self
    }

    /// Attaches an exit observer to the run's background process sessions.
    #[must_use]
    pub fn with_process_observer(
        mut self,
        observer: guffbolt::tools::process::ProcessExitObserver,
    ) -> Self {
        self.sessions = self.sessions.with_exit_observer(observer);
        self
    }

    /// The same run, whose guest agent holds to `sizes`: what the runner
    /// starts every sandbox's guest agent with.
    #[must_use]
    pub const fn with_sizes(mut self, sizes: Sizes) -> Self {
        self.sizes = sizes;
        self
    }

    /// The same run, whose wire takes an image with a call's result, or
    /// not.
    #[must_use]
    pub const fn with_image_input(mut self, image_input: bool) -> Self {
        self.image_input = image_input;
        self
    }

    /// The same run, with a browser shared by its loops when available.
    #[must_use]
    pub const fn with_browser(mut self, browser: Option<&'run dyn Browser>) -> Self {
        self.browser = browser;
        self
    }

    /// The same run, with workspace MCP servers connected lazily at startup.
    #[must_use]
    pub const fn with_mcp_servers(mut self, mcp_servers: &'run [McpServerPolicy<'run>]) -> Self {
        self.mcp_servers = mcp_servers;
        self
    }

    /// The same run, connecting MCP servers through `mcp_connector`.
    #[must_use]
    pub const fn with_mcp_connector(mut self, mcp_connector: &'run dyn McpConnector) -> Self {
        self.mcp_connector = mcp_connector;
        self
    }
}

#[cfg(any(test, feature = "test-util"))]
impl Default for Run<'_> {
    /// A run with empty memory under the default backend, sending nothing
    /// and reaching no `agentsfleetd`.
    fn default() -> Self {
        Self::new(
            Loaded::default(),
            af_egress::testing::closed(),
            &crate::verbs::CLOSED,
        )
    }
}
