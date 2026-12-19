//! Fixed vendor order, one shared deadline and at most one physical try each.

use af_core::id::Uuid7;
use af_wire::web::{SearchRequest, SearchResponse};
use garde::Valid;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

use super::{Claim, Failure, RunService, SEARCH, VendorName, WebFailure, asked, remaining, status};
use crate::Result;

impl RunService {
    /// Search under the run's current public egress policy.
    ///
    /// # Errors
    /// Refuses expired or private runs, keyless vendors, uncommitted
    /// reservations and a search that reaches its deadline or exhausts vendors.
    pub async fn web_search(
        &self,
        runner: &Uuid7,
        run: Uuid7,
        request: &Valid<SearchRequest>,
        deadline: Instant,
    ) -> Result<SearchResponse> {
        let claim = Claim {
            run: &run,
            runner,
            fence: request.fencing_token,
            call_number: request.call_number,
            call: asked(&**request)?,
        };
        timeout_at(
            deadline,
            self.search_vendors(&claim, &request.query, deadline),
        )
        .await
        .map_err(super::failure::deadline)?
    }

    async fn search_vendors(
        &self,
        claim: &Claim<'_>,
        query: &str,
        deadline: Instant,
    ) -> Result<SearchResponse> {
        let live = claim.authorize(&self.runs, None, deadline).await?;
        if let Some(answer) = claim.landed(&self.runs, &live.turn_id, SEARCH).await? {
            return Ok(answer);
        }
        let (candidates, mut wait) = self.web_candidates().await?;
        let candidate_count = candidates.len();
        let mut attempts = Vec::new();
        for (index, (name, initial_key)) in candidates.into_iter().enumerate() {
            if let Some(delay) = self.runs.web.wait(name).await {
                wait = Some(wait.map_or(delay, |previous| previous.min(delay)));
                continue;
            }
            // Use the freshly loaded key for the first vendor; re-verify before fallback
            // so a removed platform key cannot order a second call after a slow first call.
            let key = if index == 0 {
                initial_key
            } else if let Some(refreshed) = self.web_key(name).await? {
                refreshed
            } else {
                continue;
            };
            let clients = self.runs.web.clients().await?;
            let fleet = claim
                .authorize(&self.runs, Some((name, SEARCH)), deadline)
                .await?
                .fleet_id;
            let vendors_left = u32::try_from(candidate_count - index).unwrap_or(1);
            let budget = remaining(deadline)? / vendors_left;
            let start = Instant::now();
            let result =
                tokio::time::timeout(budget, clients.vendor(name).search(&key, query, budget))
                    .await
                    .unwrap_or(Err(WebFailure::Transport));
            self.web_observed(claim, &fleet, name, SEARCH, start, result.as_ref().err())
                .await;
            match result {
                Ok(results) => {
                    let answer = SearchResponse {
                        vendor: name.name().to_owned(),
                        results,
                    };
                    claim
                        .answered(&self.runs, &live.turn_id, (name, SEARCH), &answer)
                        .await;
                    return Ok(answer);
                }
                Err(failed) => attempts.push((name, status(&failed))),
            }
        }
        remaining(deadline)?;
        if !attempts.is_empty() {
            return Err(Failure::Vendors(attempts).into());
        }
        Err(wait.map_or(Failure::Unconfigured, Failure::Cooling).into())
    }

    /// The remaining eligible vendor count determines how much of the shared
    /// deadline the first physical call may spend.
    async fn web_candidates(
        &self,
    ) -> Result<(
        Vec<(VendorName, af_crypto::secret::SecretString)>,
        Option<Duration>,
    )> {
        let mut eligible = Vec::new();
        let mut wait = None;
        for name in [VendorName::Parallel, VendorName::Exa] {
            let Some(key) = self.web_key(name).await? else {
                continue;
            };
            if let Some(delay) = self.runs.web.wait(name).await {
                wait = Some(wait.map_or(delay, |previous: Duration| previous.min(delay)));
            } else {
                eligible.push((name, key));
            }
        }
        Ok((eligible, wait))
    }
}
