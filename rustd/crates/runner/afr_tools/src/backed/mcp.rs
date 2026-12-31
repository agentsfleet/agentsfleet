//! Workspace remote HTTPS MCP server lazy connection, shared discovery caching,
//! per-server rate-limit cooldowns, deferred tool loading, and output secret
//! scrubbing.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::producers::mcp as mcp_metrics;
use af_observability::semconv::RUNNER_SCOPE_NAME;
use af_wire::policy::McpServerPolicy;
use guffbolt::tools::mcp::Server;
use guffbolt::tools::outbound::Outbound;
use guffbolt::tools::{Context, ContextTool, Handler};
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use moka::future::Cache;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::OnceCell;
use tracing::Instrument as _;

use crate::catalog::TOOL_SEARCH;
use crate::egress::Egressed;
use crate::run::Run;
use crate::runtime::{RunTool, ToolContext};

/// How long one workspace MCP server may take to start and list its tools
/// before the run goes on without it.
// limit: TL20
pub const MCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long discovered tool handles remain cached per workspace server key.
// limit: TL27
pub const MCP_DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(300);
/// Maximum number of workspace-scoped MCP server entries held in memory.
// limit: TL28
pub const MCP_DISCOVERY_CACHE_MAX_ENTRIES: u64 = 256;
/// Initial cooldown after an MCP connect receives HTTP 429 or 529.
// limit: TL29
pub const MCP_RATE_LIMIT_BASE_COOLDOWN: Duration = Duration::from_secs(15);
/// Maximum exponential cooldown backoff after repeated HTTP 429 or 529 responses.
// limit: TL30
pub const MCP_RATE_LIMIT_MAX_COOLDOWN: Duration = Duration::from_secs(300);

/// Prefix shared by every remote MCP tool name (`mcp__<slug>__<tool>`).
const MCP_TOOL_PREFIX: &str = "mcp__";
/// What a search that found nothing reads back.
const FOUND_NOTHING: &str = "no deferred tool matches";
/// The default number of deferred tools offered after one search.
const DEFAULT_MATCHES: usize = 8;
/// What a search that loaded tools reads back last.
const LOADED: &str = "These tools are offered from your next step.";

/// Structured warning event emitted when a workspace MCP server fails to
/// connect or advertise tools.
const EVENT_MCP_CONNECT_FAILED: &str = "mcp_server_connect_failed";
/// Structured warning event emitted when a connect attempt is skipped because
/// the server is cooling down after an HTTP 429 or 529 response.
const EVENT_MCP_CONNECT_SKIPPED_COOLDOWN: &str = "mcp_server_connect_skipped_cooldown";
/// Structured info event emitted for each MCP tool invocation.
const EVENT_MCP_CALL: &str = "mcp_tool_call";

/// Cached tool list for one workspace-scoped MCP server.
type CachedTools = Arc<Vec<Arc<ContextTool<'static>>>>;

/// Multi-tenant cache key identifying one workspace's remote MCP server
/// configuration and resolved credential fingerprint without storing raw secret
/// values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct McpCacheKey {
    workspace_id: String,
    slug: String,
    endpoint_url: String,
    auth_kind: String,
    secret_name: Option<String>,
    auth_header: Option<String>,
    auth_digest: String,
}

impl McpCacheKey {
    fn of(workspace_id: &str, server: &McpServerPolicy<'_>, auth_digest: String) -> Self {
        Self {
            workspace_id: workspace_id.to_owned(),
            slug: server.slug.as_ref().to_owned(),
            endpoint_url: server.endpoint_url.as_ref().to_owned(),
            auth_kind: server.auth_kind.as_ref().to_owned(),
            secret_name: server.secret_name.as_deref().map(str::to_owned),
            auth_header: server.auth_header.as_deref().map(str::to_owned),
            auth_digest,
        }
    }
}

/// Computes a SHA-256 fingerprint over the admitted URL and resolved auth
/// headers so secret rotation busts the cache immediately without keeping raw
/// credentials in [`McpCacheKey`].
fn auth_fingerprint(admitted_url: &str, headers: &[(String, String)]) -> String {
    let mut sorted: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    sorted.sort_unstable();
    let encoded = serde_json::to_vec(&(admitted_url, sorted)).unwrap_or_default();
    af_core::etag::sha256_hex(&encoded)
}

#[derive(Debug, Clone, Copy)]
struct RateLimitCooldown {
    until: Instant,
    streak: u32,
}

/// Process-wide bounded cache coalescing concurrent MCP server discovery calls
/// and enforcing exponential per-server cooldowns after HTTP 429 or 529 errors.
///
/// Every entry and cooldown is isolated by `(workspace_id, slug, endpoint_url,
/// auth_kind, secret_name, auth_header, auth_digest)` and never contains raw
/// secret material.
#[derive(Clone)]
pub struct McpDiscoveryCache {
    entries: Cache<McpCacheKey, CachedTools>,
    cooldowns: Cache<McpCacheKey, RateLimitCooldown>,
    base_cooldown: Duration,
    max_cooldown: Duration,
}

impl fmt::Debug for McpDiscoveryCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpDiscoveryCache")
            .field("entry_count", &self.entries.entry_count())
            .field("cooldown_count", &self.cooldowns.entry_count())
            .finish_non_exhaustive()
    }
}

impl Default for McpDiscoveryCache {
    fn default() -> Self {
        Self::new()
    }
}

impl McpDiscoveryCache {
    /// Creates a cache using the repository's default TTL, capacity, and
    /// rate-limit cooldown limits.
    #[must_use]
    pub fn new() -> Self {
        Self::with_settings(
            MCP_DISCOVERY_CACHE_TTL,
            MCP_DISCOVERY_CACHE_MAX_ENTRIES,
            MCP_RATE_LIMIT_BASE_COOLDOWN,
            MCP_RATE_LIMIT_MAX_COOLDOWN,
        )
    }

    /// Creates a cache with explicit TTL, capacity, and rate-limit cooldown
    /// bounds.
    #[must_use]
    pub fn with_settings(
        ttl: Duration,
        max_entries: u64,
        base_cooldown: Duration,
        max_cooldown: Duration,
    ) -> Self {
        Self {
            entries: Cache::builder()
                .max_capacity(max_entries)
                .time_to_live(ttl)
                .build(),
            cooldowns: Cache::builder()
                .max_capacity(max_entries)
                // Retain the failure streak longer than max_cooldown so a
                // repeated 429/529 right after max_cooldown expires stays at
                // the cap instead of resetting to base_cooldown without a
                // successful connect.
                .time_to_live(max_cooldown.saturating_mul(2))
                .build(),
            base_cooldown,
            max_cooldown,
        }
    }

    async fn active_cooldown(&self, key: &McpCacheKey, now: Instant) -> Option<Duration> {
        let state = self.cooldowns.get(key).await?;
        state.until.checked_duration_since(now)
    }

    async fn record_rate_limit(&self, key: McpCacheKey, now: Instant) -> Duration {
        let prev_streak = self.cooldowns.get(&key).await.map_or(0, |s| s.streak);
        let shift = prev_streak.min(16);
        let multiplier = 1_u32.checked_shl(shift).unwrap_or(u32::MAX);
        let delay = self
            .base_cooldown
            .saturating_mul(multiplier)
            .min(self.max_cooldown);
        let next = RateLimitCooldown {
            until: now.checked_add(delay).unwrap_or(now),
            streak: prev_streak.saturating_add(1),
        };
        self.cooldowns.insert(key, next).await;
        delay
    }

    async fn clear_cooldown(&self, key: &McpCacheKey) {
        self.cooldowns.invalidate(key).await;
    }
}

/// Returns the server slug encoded in an MCP tool name (`mcp__<slug>__<tool>`).
#[must_use]
pub fn mcp_tool_slug(tool_name: &str) -> Option<&str> {
    tool_name
        .strip_prefix(MCP_TOOL_PREFIX)
        .and_then(|rest| rest.split_once("__"))
        .filter(|(slug, tool)| !slug.is_empty() && !tool.is_empty())
        .map(|(slug, _tool)| slug)
}

/// Returns `true` when `tool_name` follows the `mcp__<slug>__<tool>` naming convention.
#[must_use]
pub fn is_mcp_tool_name(tool_name: &str) -> bool {
    mcp_tool_slug(tool_name).is_some()
}

/// Result future returned by [`McpTransport::connect`].
pub type McpConnectFuture<'a> =
    Pin<Box<dyn Future<Output = crate::Result<Vec<Box<ContextTool<'static>>>>> + Send + 'a>>;

/// Connector seam for initializing one remote MCP server and discovering its tools.
///
/// Production runs use [`HttpMcpTransport`]; tests can inject a local fake
/// without weakening SSRF protection in `guffbolt::tools::mcp::Server::http`.
pub trait McpTransport: fmt::Debug + Send + Sync {
    /// Connects to `server` through `outbound` and returns its discovered tools.
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a>;
}

/// Production connector speaking Streamable HTTP MCP through `guffbolt`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpMcpTransport;

/// Process-wide singleton of [`HttpMcpTransport`].
pub static HTTP_MCP_TRANSPORT: HttpMcpTransport = HttpMcpTransport;

impl HttpMcpTransport {
    async fn connect_with_timeout(
        server: &McpServerPolicy<'_>,
        outbound: &dyn Outbound,
        timeout: Duration,
    ) -> crate::Result<Vec<Box<ContextTool<'static>>>> {
        let fut = async {
            let connected =
                Server::http(server.slug.as_ref(), server.endpoint_url.as_ref(), outbound).await?;
            Self::list_tools(Arc::new(connected)).await
        };
        tokio::time::timeout(timeout, fut).await.map_or_else(
            |_elapsed| {
                Err(crate::error::mcp_connect_timeout(
                    server.slug.as_ref(),
                    timeout,
                ))
            },
            |res| res.map_err(crate::Error::from),
        )
    }

    async fn list_tools(
        server: Arc<Server>,
    ) -> guffbolt::tools::mcp::Result<Vec<Box<ContextTool<'static>>>> {
        let listed = server.tools().await?;
        Ok(listed
            .into_iter()
            .map(|tool| Box::new(tool) as Box<ContextTool<'static>>)
            .collect())
    }
}

impl McpTransport for HttpMcpTransport {
    fn connect<'a>(
        &'a self,
        server: &'a McpServerPolicy<'_>,
        outbound: &'a dyn Outbound,
    ) -> McpConnectFuture<'a> {
        Box::pin(Self::connect_with_timeout(
            server,
            outbound,
            MCP_CONNECT_TIMEOUT,
        ))
    }
}

struct LazyServer<'b> {
    slug: String,
    tools: OnceCell<Vec<Box<RunTool<'b>>>>,
}

impl fmt::Debug for LazyServer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LazyServer")
            .field("slug", &self.slug)
            .field("connected", &self.tools.initialized())
            .finish()
    }
}

type ConnectResultFuture<'a, 'b> =
    Pin<Box<dyn Future<Output = Result<Vec<Box<RunTool<'b>>>, ()>> + Send + 'a>>;

/// Erases `Run<'run>`'s inner lifetime so [`LazyMcp<'b>`] carries only the
/// single borrow lifetime `'b` matching [`crate::RunTools<'b>`].
trait ServerConnector<'b>: fmt::Debug + Send + Sync {
    fn connect_server<'a>(&'a self, index: usize) -> ConnectResultFuture<'a, 'b>;
}

#[derive(Debug)]
struct RunServerConnector<'b, 'run> {
    run: &'b Run<'run>,
    outbound: Egressed<'b, 'run>,
}

impl<'b> ServerConnector<'b> for RunServerConnector<'b, '_> {
    fn connect_server<'a>(&'a self, index: usize) -> ConnectResultFuture<'a, 'b> {
        Box::pin(async move {
            let Some(policy) = self.run.mcp_servers.get(index) else {
                return Err(());
            };
            connect_one(self.run, &self.outbound, policy).await
        })
    }
}

/// Per-run lazy MCP server registry.
///
/// Servers are never contacted at run start. A server connects on first
/// `tool_search` call (connecting all configured servers concurrently) or on
/// first direct call to one of its `mcp__<slug>__*` tools (connecting only
/// that server).
pub struct LazyMcp<'b> {
    connector: Box<dyn ServerConnector<'b> + 'b>,
    servers: Vec<LazyServer<'b>>,
    loaded: Mutex<BTreeSet<String>>,
}

impl fmt::Debug for LazyMcp<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LazyMcp")
            .field("servers", &self.servers)
            .finish_non_exhaustive()
    }
}

impl<'b> LazyMcp<'b> {
    /// Creates a lazy registry over `run.mcp_servers` with zero outbound calls.
    pub(crate) fn new<'run>(run: &'b Run<'run>, outbound: Egressed<'b, 'run>) -> Self {
        let servers = run
            .mcp_servers
            .iter()
            .map(|policy| LazyServer {
                slug: policy.slug.as_ref().to_owned(),
                tools: OnceCell::new(),
            })
            .collect();
        Self {
            connector: Box::new(RunServerConnector { run, outbound }),
            servers,
            loaded: Mutex::default(),
        }
    }

    fn loaded_guard(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.loaded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns `true` when `tool_name` addresses one of this run's configured
    /// MCP server slugs.
    #[must_use]
    pub fn handles(&self, tool_name: &str) -> bool {
        let Some(slug) = mcp_tool_slug(tool_name) else {
            return false;
        };
        self.servers.iter().any(|server| server.slug == slug)
    }

    /// Connects every configured MCP server concurrently (successful connects
    /// are cached for the rest of the run; failed or cooldown-skipped servers
    /// may be retried on a later call in the same run).
    pub async fn ensure_all_connected(&self) {
        let _ = futures_util::future::join_all(self.servers.iter().enumerate().map(
            async |(index, server)| {
                if server
                    .tools
                    .get_or_try_init(async || self.connector.connect_server(index).await)
                    .await
                    .is_err()
                {
                    // Failure or cooldown skip is already logged and metered;
                    // leaving the cell unset allows retry on a later call.
                }
            },
        ))
        .await;
    }

    /// Connects only the server matching `tool_name`'s `mcp__<slug>__*` prefix
    /// and returns the matching tool if discovered and safe.
    pub async fn ensure_server_for_tool(&self, tool_name: &str) -> Option<&RunTool<'_>> {
        let slug = mcp_tool_slug(tool_name)?;
        let (index, server) = self
            .servers
            .iter()
            .enumerate()
            .find(|(_idx, server)| server.slug == slug)?;
        let tools = server
            .tools
            .get_or_try_init(async || self.connector.connect_server(index).await)
            .await
            .ok()?;
        tools
            .iter()
            .map(Box::as_ref)
            .find(|tool| tool.name() == tool_name)
    }

    /// Returns tool specs for already-connected deferred MCP tools loaded by
    /// `tool_search`, without locking across the returned borrow or connecting
    /// any server.
    #[must_use]
    pub fn loaded_specs(&self) -> Vec<ToolSpec<'_>> {
        let loaded = self.loaded_guard();
        if loaded.is_empty() {
            return Vec::new();
        }
        let mut specs = Vec::new();
        for server in &self.servers {
            if let Some(tools) = server.tools.get() {
                for tool in tools {
                    let spec = tool.spec();
                    if loaded.contains(spec.name) {
                        specs.push(spec);
                    }
                }
            }
        }
        drop(loaded);
        specs
    }

    /// Returns references to every MCP tool already connected during this run.
    #[must_use]
    pub fn connected_tools(&self) -> Vec<&RunTool<'_>> {
        let mut out = Vec::new();
        for server in &self.servers {
            if let Some(tools) = server.tools.get() {
                out.extend(tools.iter().map(Box::as_ref));
            }
        }
        out
    }

    /// Connects all configured MCP servers if needed, scores their tools
    /// against `query`, records the top `limit` matches as loaded, and returns
    /// their `(name, description)` pairs.
    pub async fn search(&self, query: &str, limit: usize) -> Vec<(String, String)> {
        self.ensure_all_connected().await;
        let words: Vec<String> = query
            .split(|character: char| !character.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut scored: Vec<(usize, usize, String, String)> = Vec::new();
        let mut order = 0_usize;
        for server in &self.servers {
            if let Some(tools) = server.tools.get() {
                for tool in tools {
                    let spec = tool.spec();
                    let haystack = format!("{} {}", spec.name, spec.description).to_lowercase();
                    let score = words
                        .iter()
                        .filter(|word| haystack.contains(word.as_str()))
                        .count();
                    if score > 0 {
                        scored.push((
                            score,
                            order,
                            spec.name.to_owned(),
                            spec.description.to_owned(),
                        ));
                    }
                    order = order.saturating_add(1);
                }
            }
        }
        scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
        scored.truncate(limit);
        let found: Vec<(String, String)> = scored
            .into_iter()
            .map(|(_score, _order, name, description)| (name, description))
            .collect();
        let mut loaded = self.loaded_guard();
        for (name, _description) in &found {
            loaded.insert(name.clone());
        }
        drop(loaded);
        found
    }
}

/// `tool_search`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LazySearchQuery {
    /// What the tool should do, in a few words, such as `create github issue`.
    query: String,
    /// The most tools to load, eight when absent.
    #[serde(default)]
    limit: Option<usize>,
}

/// Lazy `tool_search` handler that connects workspace MCP servers on demand
/// when the model searches for them.
#[derive(Debug)]
pub(crate) struct LazyToolSearch<'b> {
    mcp: Arc<LazyMcp<'b>>,
}

impl<'b> LazyToolSearch<'b> {
    pub(crate) const fn new(mcp: Arc<LazyMcp<'b>>) -> Self {
        Self { mcp }
    }
}

impl Handler for LazyToolSearch<'_> {
    const NAME: &'static str = TOOL_SEARCH;
    const DESCRIPTION: &'static str = "Search the tools this run holds but has not offered you, \
        by what you need them to do, and load the best matches: each is named with what it \
        does, and offered to you from your next step.";
    type Arguments = LazySearchQuery;

    fn run(
        &self,
        arguments: LazySearchQuery,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        let limit = arguments.limit.unwrap_or(DEFAULT_MATCHES);
        let query = arguments.query;
        let mcp = Arc::clone(&self.mcp);
        async move {
            let found = mcp.search(&query, limit).await;
            let answer = if found.is_empty() {
                format!("{FOUND_NOTHING} {query}")
            } else {
                let mut lines: Vec<String> = found
                    .iter()
                    .map(|(name, description)| format!("{name}: {description}"))
                    .collect();
                lines.push(LOADED.to_owned());
                lines.join("\n")
            };
            ToolOutput::succeeded(answer)
        }
    }
}

async fn admit_cache_key(
    run: &Run<'_>,
    outbound: &dyn Outbound,
    server: &McpServerPolicy<'_>,
    started: Instant,
) -> Result<McpCacheKey, ()> {
    // Always admit through this run's egress policy and resolve its current
    // credentials before consulting the cache, so restricted fleets fail
    // closed and rotated secrets immediately bust stale cache entries.
    let Ok(admitted) = outbound.connect("mcp", server.endpoint_url.as_ref()).await else {
        mcp_metrics::connect_observed(McpOutcome::Failed, started.elapsed());
        tracing::warn!(
            event = EVENT_MCP_CONNECT_FAILED,
            run_id = run.run_id,
            slug = server.slug.as_ref(),
            error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
            error_class = "egress_refused",
        );
        return Err(());
    };
    let auth_digest = auth_fingerprint(&admitted.url, &admitted.headers);
    Ok(McpCacheKey::of(run.workspace_id, server, auth_digest))
}

async fn connect_one<'b>(
    run: &'b Run<'_>,
    outbound: &dyn Outbound,
    server: &McpServerPolicy<'_>,
) -> Result<Vec<Box<RunTool<'b>>>, ()> {
    let connect_started = Instant::now();
    let server_slug = server.slug.as_ref();
    // Bypass shared caching when `workspace_id` is empty so callers that omit
    // a workspace scope can never share cached handles across tenants.
    let cache = run
        .mcp_cache
        .as_ref()
        .filter(|_| !run.workspace_id.is_empty());
    let key = if cache.is_some() {
        Some(admit_cache_key(run, outbound, server, connect_started).await?)
    } else {
        None
    };

    if let (Some(cache), Some(key)) = (cache, key.as_ref())
        && let Some(remaining) = cache.active_cooldown(key, connect_started).await
    {
        mcp_metrics::connect_observed(McpOutcome::Failed, connect_started.elapsed());
        let retry_after_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX);
        tracing::warn!(
            event = EVENT_MCP_CONNECT_SKIPPED_COOLDOWN,
            run_id = run.run_id,
            slug = server_slug,
            retry_after_ms,
        );
        return Err(());
    }

    let outcome = fetch_tools_cached(run, outbound, server, cache, key, connect_started).await?;
    mcp_metrics::connect_observed(McpOutcome::Ok, connect_started.elapsed());
    let mut held = Vec::new();
    register_safe_tools(run, server_slug, &outcome, &mut held).await;
    Ok(held)
}

async fn fetch_tools_cached(
    run: &Run<'_>,
    outbound: &dyn Outbound,
    server: &McpServerPolicy<'_>,
    cache: Option<&McpDiscoveryCache>,
    key: Option<McpCacheKey>,
    connect_started: Instant,
) -> Result<CachedTools, ()> {
    let server_slug = server.slug.as_ref();
    let connect_span = tracing::info_span!(
        target: RUNNER_SCOPE_NAME,
        "mcp.connect",
        slug = server_slug,
    );
    let wrap = |tools: Vec<Box<ContextTool<'static>>>| {
        Arc::new(
            tools
                .into_iter()
                .map(Arc::<ContextTool<'static>>::from)
                .collect::<Vec<_>>(),
        )
    };
    let outcome: Result<CachedTools, Arc<crate::Error>> =
        if let (Some(cache), Some(key)) = (cache, key) {
            let cache_for_init = cache.clone();
            let key_for_init = key.clone();
            cache
                .entries
                .try_get_with(key, async move {
                    match run
                        .mcp_transport
                        .connect(server, outbound)
                        .instrument(connect_span)
                        .await
                    {
                        Ok(tools) => {
                            cache_for_init.clear_cooldown(&key_for_init).await;
                            Ok(wrap(tools))
                        }
                        Err(upstream) => {
                            log_and_record_connect_failure(
                                run,
                                server_slug,
                                &upstream,
                                Some((&cache_for_init, key_for_init)),
                                connect_started.elapsed(),
                            )
                            .await;
                            Err(upstream)
                        }
                    }
                })
                .await
        } else {
            match run
                .mcp_transport
                .connect(server, outbound)
                .instrument(connect_span)
                .await
            {
                Ok(tools) => Ok(wrap(tools)),
                Err(upstream) => {
                    log_and_record_connect_failure(
                        run,
                        server_slug,
                        &upstream,
                        None,
                        connect_started.elapsed(),
                    )
                    .await;
                    Err(Arc::new(upstream))
                }
            }
        };
    outcome.map_err(|_already_logged| ())
}

async fn log_and_record_connect_failure(
    run: &Run<'_>,
    slug: &str,
    upstream: &crate::Error,
    cooldown: Option<(&McpDiscoveryCache, McpCacheKey)>,
    elapsed: Duration,
) {
    mcp_metrics::connect_observed(McpOutcome::Failed, elapsed);
    let error_code = upstream.code().as_str();
    let (error_class, http_status) = (upstream.mcp_error_class(), upstream.mcp_http_status());
    if matches!(http_status, Some(429 | 529))
        && let Some((cache, key)) = cooldown
    {
        let delay = cache.record_rate_limit(key, Instant::now()).await;
        let cooldown_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        tracing::warn!(
            event = EVENT_MCP_CONNECT_FAILED,
            run_id = run.run_id,
            slug,
            error_code,
            error_class,
            http_status,
            cooldown_ms,
        );
    } else {
        tracing::warn!(
            event = EVENT_MCP_CONNECT_FAILED,
            run_id = run.run_id,
            slug,
            error_code,
            error_class,
            http_status,
        );
    }
}

async fn register_safe_tools<'b>(
    run: &'b Run<'_>,
    slug: &str,
    tools: &[Arc<ContextTool<'static>>],
    held: &mut Vec<Box<RunTool<'b>>>,
) {
    let mut guard = run.egress.lock().await;
    for tool in tools {
        let spec = tool.spec();
        let mut safe = |value: &str| matches!(guard.web_text(value), Ok(Cow::Borrowed(_)));
        if !safe(spec.name) || !safe(spec.description) || !safe_schema(spec.parameters, &mut safe) {
            let (run_id, error_code, event) = (
                run.run_id,
                af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                "mcp_tool_dropped",
            );
            tracing::warn!(event, run_id, slug, error_code);
            continue;
        }
        held.push(Box::new(ScrubbedMcpTool {
            tool: Arc::clone(tool),
            slug: slug.to_owned(),
            run,
        }) as Box<RunTool<'b>>);
    }
}

// Check the decoded strings, including property names. Serializing first would
// escape quotes and newlines inside a credential before the matcher sees them.
fn safe_schema(value: &Value, safe: &mut impl FnMut(&str) -> bool) -> bool {
    match value {
        Value::String(text) => safe(text),
        Value::Array(items) => items.iter().all(|item| safe_schema(item, safe)),
        Value::Object(fields) => fields
            .iter()
            .all(|(key, item)| safe(key) && safe_schema(item, safe)),
        _ => true,
    }
}

/// Wraps one MCP tool so its returned text is scrubbed against both declared
/// static secrets (including the server's auth token) and minted run tokens,
/// and records per-call timing logs.
#[derive(Debug)]
struct ScrubbedMcpTool<'b, 'run> {
    tool: Arc<ContextTool<'static>>,
    slug: String,
    run: &'b Run<'run>,
}

impl Describe for ScrubbedMcpTool<'_, '_> {
    fn guidance(&self) -> &'static str {
        self.tool.guidance()
    }

    fn spec(&self) -> ToolSpec<'_> {
        self.tool.spec()
    }
}

impl<'call, 'run> Tool<ToolContext<'call, 'run>> for ScrubbedMcpTool<'_, '_> {
    fn call<'a>(&'a self, arguments: &'a Value, cx: ToolContext<'call, 'run>) -> ToolFuture<'a>
    where
        ToolContext<'call, 'run>: 'a,
    {
        Box::pin(async move {
            let started = Instant::now();
            let context = Context {
                call_ref: cx.call_ref,
                run_id: cx.run.run_id,
                wake: None,
            };
            let slug = self.slug.as_str();
            let tool = self.tool.name();
            let call_span = tracing::info_span!(
                target: RUNNER_SCOPE_NAME,
                "mcp.tool_call",
                slug,
                tool,
            );
            let mut output = self
                .tool
                .call(arguments, context)
                .instrument(call_span)
                .await;
            scrub_output(self.run, &mut output);
            let elapsed = started.elapsed();
            let duration_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            let (outcome, metric_outcome) = if output.error_code.is_some() {
                ("failed", McpOutcome::Failed)
            } else {
                ("ok", McpOutcome::Ok)
            };
            mcp_metrics::call_observed(metric_outcome, elapsed);
            tracing::info!(
                event = EVENT_MCP_CALL,
                run_id = cx.run.run_id,
                slug = %self.slug,
                tool = self.tool.name(),
                duration_ms,
                outcome,
            );
            output
        })
    }
}

fn scrub_output(run: &Run<'_>, output: &mut ToolOutput) {
    if let Cow::Owned(cleaned) = run.text_mask.mask(&output.text) {
        output.text = cleaned;
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mcp_metrics_tests.rs"]
mod metrics_tests;
