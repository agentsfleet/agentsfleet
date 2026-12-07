//! What the frame prices from the caches: the funds floor, each run's book,
//! and the known request lines of a run the batch refused.

use std::collections::HashSet;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::report::RenewRequest;
use afd_billing::rates::Estimate;
use jiff::Timestamp;

use super::EVENT_FRAME_FAILED;
use super::rows::Found;
use crate::error::Result;
use crate::run::pull::RunService;
use crate::run::renew::Renewing;
use crate::run::usage::Pricing;

impl RunService {
    /// The payers this tick's funds check found short, checked once each, against
    /// the floor of the payer's dearest run.
    ///
    /// Only every [`FUNDS_CHECK_TICKS`](afd_runner::timing::FUNDS_CHECK_TICKS)th tick checks:
    /// the cadence is the gateway session's, so a reconnect checks on its first
    /// tick.
    pub(super) async fn refusals<'a>(
        &self,
        batch: &[(&'a Found, &RenewRequest)],
        funds_due: bool,
        now: Timestamp,
    ) -> HashSet<(&'a Uuid7, &'a Uuid7)> {
        let mut short = HashSet::new();
        if !funds_due {
            return short;
        }
        for (payer, first, rest) in by_payer(batch) {
            let first = (
                first,
                self.cached_floor(&first.renewing(), first, now).await,
            );
            let mut floors = Vec::with_capacity(rest.len());
            for &row in &rest {
                floors.push((row, self.cached_floor(&row.renewing(), row, now).await));
            }
            let (row, estimate) = dearest(first, floors);
            if self
                .funds_cover_at(&row.renewing(), &row.id, row.id.as_str(), estimate)
                .await
                .is_err()
            {
                short.insert(payer);
            }
        }
        short
    }

    /// The funds check's floor, priced from the book cached at the row's
    /// catalogue version: a warm replica reads no price.
    async fn cached_floor(
        &self,
        renewing: &Renewing,
        row: &Found,
        now: Timestamp,
    ) -> Result<Estimate, Arc<crate::Error>> {
        let posture = Pricing::posture_of(&renewing.posture).map_err(Arc::new)?;
        let pricing = self
            .runs
            .prices()
            .try_get_or_load(
                self.runs.pool(),
                posture,
                &row.provider,
                &row.model,
                Some(row.catalogue_version),
            )
            .await?;
        afd_billing::Accounts::estimate_from_with(
            pricing.book(),
            posture,
            now,
            self.runs.limits().billing_rates,
        )
        .map_err(|fault| Arc::new(crate::Error::from(fault)))
    }

    /// The run's pricing, from the price books by catalogue version.
    ///
    /// # Errors
    /// The run's stored posture is none this daemon writes.
    pub(super) async fn pricing_of(&self, row: &Found) -> Result<Arc<Pricing>> {
        let posture = Pricing::posture_of(&row.posture)?;
        Ok(self
            .runs
            .prices()
            .get_or_load(
                self.runs.pool(),
                posture,
                &row.provider,
                &row.model,
                Some(row.catalogue_version),
                crate::run::cache::LABEL_BATCH,
            )
            .await)
    }

    /// Logs a refused run's known request lines, as the per-run path does.
    /// A failure is the line's to retry with the next frame.
    pub(super) async fn known_lines(
        &self,
        runner_id: &Uuid7,
        row: &Found,
        request: &RenewRequest,
        now: Timestamp,
    ) {
        if request.requests.0.is_empty() {
            return;
        }
        if let Err(fault) = self.record_known(runner_id, row, request, now).await {
            let run = row.id.as_str();
            let code = fault.code().as_str();
            tracing::warn!(
                run_id = run,
                error_code = code,
                event = EVENT_FRAME_FAILED,
                "a refused run's known request lines were not logged"
            );
        }
    }

    async fn record_known(
        &self,
        runner_id: &Uuid7,
        row: &Found,
        request: &RenewRequest,
        now: Timestamp,
    ) -> Result<()> {
        let pricing = self.pricing_of(row).await?;
        self.runs
            .record_known_requests(runner_id, &row.id, &pricing, &request.requests.0, now)
            .await?;
        Ok(())
    }
}

/// A run's funds floor, or the fault that kept it from being priced.
type Floor = core::result::Result<Estimate, Arc<crate::Error>>;

/// The batch's runs grouped by the payer that funds them, in the order each
/// payer first appears: each payer's first run, then the rest of its runs.
fn by_payer<'a>(
    batch: &[(&'a Found, &RenewRequest)],
) -> Vec<((&'a Uuid7, &'a Uuid7), &'a Found, Vec<&'a Found>)> {
    let mut groups: Vec<((&Uuid7, &Uuid7), &Found, Vec<&Found>)> = Vec::new();
    for &(row, _request) in batch {
        let payer = (&row.tenant_id, &row.workspace_id);
        match groups
            .iter_mut()
            .find(|(known, _first, _rest)| *known == payer)
        {
            Some((_payer, _first, rest)) => rest.push(row),
            None => groups.push((payer, row, Vec::new())),
        }
    }
    groups
}

/// The run whose floor a payer's funds must cover: the dearest of `first`
/// and `rest`, whichever order the frame listed them in.
///
/// A run whose floor could not be priced never stands in for one that could,
/// so a payer is admitted unchecked only when none of its runs can be priced,
/// and then with the first fault, as an unreadable gate is on the per-run path.
fn dearest<T>(first: (T, Floor), rest: Vec<(T, Floor)>) -> (T, Floor) {
    rest.into_iter()
        .fold(first, |(kept_row, kept), (row, floor)| {
            match (kept, floor) {
                (Ok(kept), Ok(floor)) => {
                    if floor.floor() > kept.floor() {
                        (row, Ok(floor))
                    } else {
                        (kept_row, Ok(kept))
                    }
                }
                (Err(_fault), Ok(floor)) => (row, Ok(floor)),
                (kept, Err(_fault)) => (kept_row, kept),
            }
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use afd_billing::Nanos;
    use afd_billing::rates::Estimate;

    use super::dearest;

    fn priced(nanos: i64) -> Estimate {
        Estimate::Priced(Nanos::from_i64(nanos))
    }

    fn fault() -> Result<Estimate, Arc<crate::Error>> {
        Err(Arc::new(crate::error::run_lost()))
    }

    /// A cheap run listed first never hides the dearer one's floor.
    #[test]
    fn the_dearest_floor_wins_whichever_run_is_listed_first() {
        let cheap_first = dearest(("cheap", Ok(priced(10))), vec![("dear", Ok(priced(900)))]);
        let dear_first = dearest(("dear", Ok(priced(900))), vec![("cheap", Ok(priced(10)))]);
        assert_eq!(cheap_first.0, "dear");
        assert_eq!(dear_first.0, "dear");
    }

    /// An unpriceable model costs nothing to admit against, so it never beats a priced one.
    #[test]
    fn an_unpriceable_run_does_not_hide_a_priced_one() {
        let chosen = dearest(
            ("free", Ok(Estimate::Unpriceable)),
            vec![("priced", Ok(priced(5)))],
        );
        assert_eq!(chosen.0, "priced");
    }

    /// A run that cannot be priced is passed over for the next that can, so a
    /// permanent fault on one run does not exempt the payer from the check.
    #[test]
    fn a_fault_never_stands_in_for_a_priced_floor() {
        let chosen = dearest(("broken", fault()), vec![("priced", Ok(priced(5)))]);
        assert!(matches!(chosen, ("priced", Ok(_))));
        let kept = dearest(("priced", Ok(priced(5))), vec![("broken", fault())]);
        assert!(matches!(kept, ("priced", Ok(_))));
    }

    /// Only a payer none of whose runs can be priced is admitted unchecked.
    #[test]
    fn a_payer_with_no_priceable_run_keeps_the_first_fault() {
        let chosen = dearest(("first", fault()), vec![("second", fault())]);
        assert!(matches!(chosen, ("first", Err(_))));
        assert!(matches!(
            dearest(("alone", fault()), Vec::new()),
            ("alone", Err(_))
        ));
    }
}
