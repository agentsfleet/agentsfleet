//! The fleet's repository, checked out on the host and imported into the
//! run's workspace, so the token that fetched it never enters the sandbox.
//!
//! ```text
//!   fetch into the workspace's mirror  (HTTPS; the token rides an in-memory header)
//!     ─► copy the mirror's objects into <stage>/<name>/.git
//!     ─► origin = the plain URL, the base branch checked out
//!     ─► pack <stage>/<name> and import it at <name>: the guest agent's user owns it
//! ```
//!
//! One mirror per workspace and repository lives under the runner's storage
//! home, so a later run fetches only what changed. The workspace gets a copy
//! through the guest agent, never a link: nothing outside the sandbox resolves
//! inside it, and no host path reaches it. Two workers never fetch into one
//! mirror at once; each mirror has its own lock.

use dashmap::DashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use afr_guest_client::GuestAgent;
use afr_tools::sandbox::Checkout;
use tokio_util::sync::CancellationToken;

use crate::error::{self, Result};
use crate::staging::Staged;

mod checkout;
mod fetch;
mod forge;

pub use self::fetch::Fetched;
pub use self::forge::{Forges, GitForge, GitHub, GitLab};

/// The suffix a repository's URL and its mirror's directory carry.
const GIT_SUFFIX: &str = ".git";
/// The step a failure names when the mirror would not fetch.
const STEP_FETCH: &str = "fetched";
/// The step a failure names when the workspace copy would not check out.
const STEP_CHECKOUT: &str = "checked out";
/// What a request's `Debug` shows in place of its token.
const REDACTED: &str = "[redacted]";
/// Why a checkout stopped before it took its mirror.
const WAIT_STOPPED: &str = "stopped while another run held the repository's mirror";

/// The repository mirrors on this host, and a lock per mirror.
#[derive(Debug)]
pub struct Mirrors {
    root: PathBuf,
    forges: Forges,
    origin_override: Option<String>,
    locks: DashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>,
}

/// One checkout's inputs. Its `Debug` names the token only as redacted, so a
/// request formatted into a log line or a panic never prints it.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    /// The workspace the run's fleet belongs to, which keys its mirrors.
    pub scope: &'a str,
    /// Which repository, at which branch.
    pub checkout: Checkout<'a>,
    /// The token the fetch presents; it stays on this host.
    pub token: &'a str,
    /// When set, proves the checked-out `HEAD` commit matches this hex OID on
    /// host before importing into the guest, and enables single-branch shallow
    /// fetching.
    pub expected_head: Option<&'a str>,
}

impl std::fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("scope", &self.scope)
            .field("checkout", &self.checkout)
            .field("token", &REDACTED)
            .field("expected_head", &self.expected_head)
            .finish()
    }
}

/// Resolved host-side mirror coordinates and fetch credentials for one checkout.
struct Target {
    mirror: PathBuf,
    url: String,
    header: zeroize::Zeroizing<String>,
    expected_head: Option<gix::hash::ObjectId>,
    shallow_branch: Option<String>,
}

impl Mirrors {
    /// Mirrors kept under `root`, resolving each checkout's remote origin and
    /// auth username dynamically through [`Forges::SHIPPED`].
    #[must_use]
    pub fn shipped(root: PathBuf) -> Self {
        Self::with_forges(root, Forges::SHIPPED)
    }

    /// Mirrors kept under `root`, resolving remotes through a custom [`Forges`]
    /// trait registry.
    #[must_use]
    pub fn with_forges(root: PathBuf, forges: Forges) -> Self {
        Self {
            root,
            forges,
            origin_override: None,
            locks: DashMap::new(),
        }
    }

    /// Mirrors kept under `root`, forcing every forge's remote URL onto
    /// `origin` (which ends in `/`) for local/test fixture mirrors.
    #[must_use]
    pub fn new(root: PathBuf, origin: impl Into<String>) -> Self {
        Self {
            root,
            forges: Forges::SHIPPED,
            origin_override: Some(origin.into()),
            locks: DashMap::new(),
        }
    }

    /// Checks `request`'s repository out into `staged`, then imports it at
    /// its name into the workspace `agent` serves; what the fetch found.
    ///
    /// # Errors
    /// The fetch, the checkout or the import failed, or `interrupt` stopped
    /// the first two.
    pub async fn land(
        &self,
        request: Request<'_>,
        staged: &Staged,
        agent: &dyn GuestAgent,
        interrupt: &CancellationToken,
    ) -> Result<Fetched> {
        let fetched = self.check_out(request, staged.path(), interrupt).await?;
        staged.import(agent, request.checkout.name).await?;
        Ok(fetched)
    }

    /// Brings `request`'s mirror up to date and checks the repository out
    /// on the host as `<into>/<name>`; what the fetch found.
    ///
    /// # Errors
    /// The fetch or the checkout failed, or `interrupt` stopped it.
    pub async fn check_out(
        &self,
        request: Request<'_>,
        into: &Path,
        interrupt: &CancellationToken,
    ) -> Result<Fetched> {
        let Checkout {
            repository,
            name,
            base,
            ..
        } = request.checkout;
        let Target {
            mirror,
            url,
            header,
            expected_head,
            shallow_branch,
        } = self.resolve_target(request)?;
        let lock = self.lock(&mirror);
        // Another run's clone can hold the mirror for as long as it takes;
        // an interrupt ends the wait, and the mirror is never taken.
        let _held = tokio::select! {
            held = lock.lock() => held,
            () = interrupt.cancelled() => {
                return Err(error::git(repository, STEP_FETCH)(WAIT_STOPPED.into()));
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let fetched = {
            let (url, mirror, stop_fetch) = (url.clone(), mirror.clone(), Arc::clone(&stop));
            blocking(interrupt, &stop, move || {
                fetch::fetch(
                    &url,
                    &mirror,
                    &header,
                    shallow_branch.as_deref(),
                    &stop_fetch,
                )
            })
            .await
            .map_err(error::git(repository, STEP_FETCH))?
        };
        let destination = into.join(name);
        let base = base.map(str::to_owned);
        let stop_checkout = Arc::clone(&stop);
        let outcome = blocking(interrupt, &stop, move || {
            checkout::check_out(
                &mirror,
                &destination,
                &url,
                base.as_deref(),
                expected_head,
                &stop_checkout,
            )
        })
        .await
        .map_err(error::git(repository, STEP_CHECKOUT))?;
        match outcome {
            checkout::CheckedOut::Landed => Ok(fetched),
            checkout::CheckedOut::Moved => {
                Err(error::config("task branch moved before initial capture"))
            }
        }
    }

    fn resolve_target(&self, request: Request<'_>) -> Result<Target> {
        let Checkout {
            provider,
            origin: checkout_origin,
            repository,
            owner,
            name,
            base,
        } = request.checkout;
        let forge = self
            .forges
            .resolve(provider)
            .ok_or_else(|| error::config("unsupported git provider for repository checkout"))?;
        let origin = resolve_origin(self.origin_override.as_deref(), checkout_origin, forge)?;
        let expected_head = request
            .expected_head
            .map(|head| {
                gix::hash::ObjectId::from_hex(head.as_bytes()).map_err(|source| {
                    error::boundary("fresh task checkout expected head is invalid", source)
                })
            })
            .transpose()?;
        let shallow_branch = expected_head.and(base).map(str::to_owned);
        let mut mirror = self.root.join(request.scope).join(forge.provider());
        for segment in owner.split('/') {
            mirror = mirror.join(segment);
        }
        mirror = mirror.join(format!("{name}{GIT_SUFFIX}"));
        let url = forge.remote_url(&origin, repository);
        let header = forge.authorization_header(request.token);
        Ok(Target {
            mirror,
            url,
            header,
            expected_head,
            shallow_branch,
        })
    }

    /// The lock for `mirror`, made the first time anyone asks for it.
    fn lock(&self, mirror: &Path) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.locks.entry(mirror.to_owned()).or_default())
    }
}

/// Resolves the effective clone origin URL: test override, validated dynamic
/// connector origin (`https://`, public host, no credentials/query/fragment),
/// or the [`GitForge`]'s default public origin.
pub(super) fn resolve_origin(
    origin_override: Option<&str>,
    checkout_origin: Option<&str>,
    forge: &dyn GitForge,
) -> Result<String> {
    if let Some(overridden) = origin_override {
        return Ok(overridden.to_owned());
    }
    if let Some(dynamic) = checkout_origin {
        if dynamic.chars().any(char::is_control) {
            return Err(error::config(
                "connector-supplied git origin contains control characters",
            ));
        }
        let trimmed = dynamic.trim();
        if trimmed.chars().any(|ch| ch.is_whitespace() || ch == '\\')
            || !trimmed.starts_with("https://")
            || trimmed.starts_with("https:///")
        {
            return Err(error::config(
                "connector-supplied git origin must be a valid https:// URL",
            ));
        }
        let parsed = url::Url::parse(trimmed).map_err(|_parse| {
            error::config("connector-supplied git origin must be a valid https URL")
        })?;
        let is_localhost = parsed.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost")
                || host.to_ascii_lowercase().ends_with(".localhost")
        });
        if parsed.scheme() != "https"
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || is_localhost
            || af_egress::blocked_literal(&parsed)
        {
            return Err(error::config(
                "connector-supplied git origin must be a public https URL without credentials or query",
            ));
        }
        let mut normalized = parsed.to_string();
        if !normalized.ends_with('/') {
            normalized.push('/');
        }
        return Ok(normalized);
    }
    Ok(forge.origin().to_owned())
}

/// Runs `work` on a blocking thread. `interrupt` raises `stop`, which the git
/// library reads between steps, and the work is still waited for, so nothing
/// writes into a stage being removed.
async fn blocking<T: Send + 'static>(
    interrupt: &CancellationToken,
    stop: &AtomicBool,
    work: impl FnOnce() -> fetch::GitResult<T> + Send + 'static,
) -> fetch::GitResult<T> {
    let task = tokio::task::spawn_blocking(work);
    tokio::pin!(task);
    let joined = tokio::select! {
        joined = &mut task => joined,
        () = interrupt.cancelled() => {
            stop.store(true, Ordering::Relaxed);
            (&mut task).await
        }
    };
    joined.map_err(fetch::GitError::from)?
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod failure_tests;

#[cfg(test)]
mod http_tests;

#[cfg(test)]
mod checkout_edges_tests;
#[cfg(test)]
mod concurrency_tests;
