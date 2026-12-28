//! The selected provider estimates the same complete request that will be sent.
use super::{super::Harness, source::Source};
use af_context::{Compaction, Group, Summary, TokenEstimator};
use guffbolt::{Conversation as _, Message, Request, Window};

pub(super) struct Estimator<'a, 's, 'run> {
    pub(super) source: &'a Source<'a>,
    pub(super) harness: &'a Harness<'s, 'run>,
    /// The provider's estimate of the request measured last, which is the one
    /// a plan sends next.
    pub(super) last: u64,
}
impl Estimator<'_, '_, '_> {
    /// The provider's estimate, corrected by what this loop's own calls cost.
    fn measure(&mut self, request: Request<'_>) -> af_context::Result<u64> {
        let estimate = self
            .harness
            .shared
            .provider
            .measure(request)
            .map_err(af_context::Error::boundary)?;
        self.last = estimate;
        Ok(self.harness.context.load.measured(estimate))
    }
}
impl TokenEstimator for Estimator<'_, '_, '_> {
    /// The loop's own request over the window `summary` and `groups` make,
    /// at the whole output allowance.
    fn continuation(
        &mut self,
        summary: Option<&Summary>,
        groups: &[Group],
    ) -> af_context::Result<u64> {
        let window = Window {
            messages: self.source.retained(summary, groups)?,
            max_output_tokens: Some(self.harness.shared.output_tokens),
        };
        let specs = self.harness.offered();
        let request = self.harness.request(&window, &specs);
        let instructions = self.harness.instructions(&request);
        self.measure(Request {
            instructions: &instructions,
            ..request
        })
    }
    fn compaction(&mut self, task: &Compaction) -> af_context::Result<u64> {
        let shared = self.harness.shared;
        let messages = [Message::user(task.input()?)];
        self.measure(Request {
            model: shared.model,
            instructions: af_context::SUMMARY_INSTRUCTIONS,
            messages: &messages,
            tools: &[],
            cache_key: shared.fleet_id,
            max_output_tokens: Some(task.output_tokens),
            reasoning_effort: None,
            single_attempt: false,
        })
    }
}
