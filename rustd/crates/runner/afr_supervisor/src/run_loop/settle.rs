//! One current-format report stays in its worker until the daemon acknowledges it.

use std::mem;

use af_wire::report::ReportResponse;
use af_wire::subagent_verb::ShareOverlay;
use af_wire::tool_detail::ToolCallRecord;
use zeroize::Zeroizing;

use super::{Run, park::Fate, segments::Stopwatch};
use crate::report::{Ending, delivery::until_acknowledged, report};
use crate::{Result, error, memory::CapturedMemory, records};

const EVENT_RECORDS_FAILED: &str = "tool_records_post_failed";

impl Run<'_> {
    /// Keeping the worker occupied bounds pending reports by admitted runs.
    /// A reconnect retries these same bytes; process loss discards them.
    pub(super) async fn settle(
        &self,
        ending: &mut Ending,
        fate: &Fate,
        settling: &Stopwatch<'_>,
        share_overlay: Option<ShareOverlay<'static>>,
    ) -> Result<()> {
        self.decisions
            .settle(&self.lessee.plane, &self.lessee.halt, &self.ids.run)
            .await?;
        let (memory, trace) = match ending.output_mut() {
            Some(output) => {
                self.post_records(&mem::take(&mut output.records)).await;
                let memory = CapturedMemory::from(mem::take(&mut output.memory));
                let trace = output
                    .trace
                    .take()
                    .map(|trace| {
                        serde_json::to_string(&trace)
                            .map(Zeroizing::new)
                            .map_err(error::encode)
                    })
                    .transpose()?;
                (memory, trace)
            }
            None => (CapturedMemory::default(), None),
        };
        let mut request = report(
            self.payload,
            ending,
            &self.meter,
            self.started.elapsed(),
            trace
                .as_deref()
                .map(|encoded| serde_json::from_str(encoded))
                .transpose()
                .map_err(error::encode)?,
            fate.parked_until(),
        );
        request.memory = memory.views();
        request.share_overlay = share_overlay;
        request.telemetry.segments = Some(self.timeline.reported(settling.elapsed()));
        request.artifacts = mem::take(&mut *self.artifacts.lock());
        let bytes = crate::report::sources::encode(&mut request)?;
        let mut attempted = false;
        let (response, retried) =
            until_acknowledged(&self.lessee.halt, self.lessee.plane.runtime, || {
                let retried = mem::replace(&mut attempted, true);
                let posting = self.lessee.plane.report(&bytes);
                async move { Ok(Some((posting.await?, retried))) }
            })
            .await?;
        if !request.artifacts.is_empty() {
            self.lessee.deliveries.notify_one();
        }
        self.reconcile_report_park(response, retried, fate);
        Ok(())
    }

    fn reconcile_report_park(&self, response: ReportResponse, retried: bool, fate: &Fate) {
        let accepted = response.park.as_ref().is_some_and(|park| {
            park.run_id == self.ids.run.as_str()
                && park.fencing_token == self.payload.fencing_token
                && park.expires_at > self.lessee.clock.now()
                && fate
                    .parked_until()
                    .is_some_and(|requested| park.expires_at <= requested)
        });
        if retried && response.ok && response.park.is_none() && fate.parked_until().is_some() {
            // A lost acknowledgement can be replayed after a fresh assignment
            // has already consumed the park. Let the next heartbeat decide
            // whether to discard it. Only a matching resume_park may take it.
            let deadline =
                af_core::clock::after(self.lessee.clock.now(), af_core::timing::HOST_HEARTBEAT_TTL);
            self.lessee.parks.settled(self.ids.run.clone(), deadline);
        } else if let Some(park) = response.park.filter(|_| accepted) {
            self.lessee
                .parks
                .settled(self.ids.run.clone(), park.expires_at);
        } else {
            self.lessee.parks.supersede(self.ids.run.clone());
        }
    }

    /// Posts each finished call's full record before the report, so "show
    /// all" has them once the run settles. A post that fails stops the rest;
    /// the report settles regardless, since the answer outweighs the detail.
    async fn post_records(&self, records: &[ToolCallRecord<'static>]) {
        if records.is_empty() {
            return;
        }
        let plane = &self.lessee.plane;
        let posted: Result<()> = async {
            for body in records::bodies(self.payload.fencing_token, records)? {
                plane
                    .retrying(|| plane.tool_calls(&self.ids.run, body.clone()))
                    .await?;
            }
            Ok(())
        }
        .await;
        if let Err(failure) = posted {
            let code = failure.code().as_str();
            let run_id = self.ids.run.as_str();
            let event = EVENT_RECORDS_FAILED;
            {
                let (error_code, message) = (
                    &code,
                    format_args!(
                        "the run's full tool records were not stored; the report still settles"
                    ),
                );
                tracing::warn!(message, error_code, run_id, event);
            };
        }
    }
}

#[cfg(test)]
#[path = "tests/settlement.rs"]
mod tests;
