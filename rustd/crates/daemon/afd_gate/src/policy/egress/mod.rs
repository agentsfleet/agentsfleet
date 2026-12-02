//! A repository binding translated into provider-neutral run rules.
//!
//! # Why a binding becomes an ALLOW-LIST of exact requests
//!
//! A minted GitHub token is scoped to repositories, which bounds WHAT a run can
//! reach but not WHAT IT CAN DO there. These rules are the second boundary: the
//! runner admits a request only if some rule names its method, its path, and —
//! where it matters — the exact values of the JSON fields that decide blast
//! radius. [`read`] is the breadth, bounded by a prefix; [`write`] is the
//! narrow set, bounded exactly.
//!
//! Ordinary runs on a write binding get one locked branch and draft Pull
//! Request rule per bound repository. Durable task runs stay read-only on the
//! runner so only the daemon's publisher advances the pull request's branch.

mod read;
mod write;

use af_fleet_runtime::config::{Access, RepositoryBinding};
use af_wire::policy::{HttpOriginPolicy, HttpRequestRule};

/// The only host these rules govern.
pub const API_HOST: &str = "api.github.com";

/// The credential admitted at that host.
pub const CREDENTIAL_GITHUB: &str = "github";

/// Why a write binding names no branch for its run to write on.
pub const DETAIL_NO_REPAIR_BRANCH: &str = "a write binding needs the branch its run authorised";

/// The rules a run's repository binding authorises.
///
/// One origin policy, for [`API_HOST`], carrying every admitted request. Every
/// bound repository gets its two read rules; an ordinary write run adds six
/// locked write rules per repository. A durable task run stays read-only on the
/// runner.
///
/// # Errors
/// A rejection, [`crate::Error::is_rejected`], for an ordinary write run with
/// no repair branch.
pub fn build<'a>(
    binding: &RepositoryBinding,
    repair_branch: Option<&str>,
    durable_task: bool,
) -> crate::Result<Vec<HttpOriginPolicy<'a>>> {
    let mut requests: Vec<HttpRequestRule<'a>> = binding
        .repositories()
        .iter()
        .flat_map(|repository| read::rules(repository))
        .collect();

    if binding.access() == Access::Write && !durable_task {
        requests.extend(write::rules(binding, repair_branch)?);
    }

    Ok(vec![HttpOriginPolicy {
        host: API_HOST.into(),
        credential_names: vec![CREDENTIAL_GITHUB.into()],
        requests,
    }])
}
#[cfg(test)]
mod tests;
