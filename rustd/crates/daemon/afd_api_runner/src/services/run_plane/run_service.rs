//! Production forwarding stays beside the seam it implements.

use super::{
    Captured, Interim, MemoryLoadResponse, MemoryPushRequest, MemoryRecallRequest,
    MemoryRecallResponse, MessageRequest, MintCredentialRequest, Minted, NotifyDelivered,
    NotifyRequest, RunPlane, Standing, SteerSender, Timestamp, ToolCallRecordsRequest,
    ToolCallRecordsStored, Uuid7,
};
use af_core::paging::{Walk, Walked};
use af_wire::access_verb::AccessRequest;
use af_wire::steer_verb::FleetSteerIntent;
use af_wire::trigger_verb::TriggerAddRequest;
use afd_fleet::run::RunService;
use afd_fleet::run::access::AccessAsked;
use afd_fleet::run::effect::{Claim, Effect};
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::subagent::{
    DefinedRole, DeliveredMessage, InvokeSubagent, KillOutcome, NewSubagentRole,
    SendSubagentMessage, SpawnedSubagent, SubagentRow,
};
use afd_ingress::trigger::TriggerRow;

/// The production plane answers it directly.
///
/// The trait is this crate's and the type is `afd_fleet`'s, which is the right
/// direction: the HTTP layer states what it needs, and the service crate stays
/// unaware that an HTTP layer exists.
impl RunPlane for RunService {
    fn web_search(
        &self,
        runner: &Uuid7,
        run: Uuid7,
        request: &garde::Valid<af_wire::web::SearchRequest>,
        deadline: tokio::time::Instant,
    ) -> impl Future<Output = afd_fleet::Result<af_wire::web::SearchResponse>> + Send {
        Self::web_search(self, runner, run, request, deadline)
    }

    fn web_extract(
        &self,
        runner: &Uuid7,
        run: Uuid7,
        request: &garde::Valid<af_wire::web::ExtractRequest>,
        deadline: tokio::time::Instant,
    ) -> impl Future<Output = afd_fleet::Result<af_wire::web::ExtractResponse>> + Send {
        Self::web_extract(self, runner, run, request, deadline)
    }

    fn load(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> impl Future<Output = afd_fleet::Result<MemoryLoadResponse<'static>>> + Send {
        Self::load(self, runner_id, run_id)
    }

    fn recall(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        request: &MemoryRecallRequest<'_>,
    ) -> impl Future<Output = afd_fleet::Result<MemoryRecallResponse<'static>>> + Send {
        Self::recall(self, runner_id, run_id, request)
    }

    fn mint(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<Minted>> + Send {
        Self::mint(self, runner_id, request, now)
    }

    fn capture(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        request: &MemoryPushRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<Captured>> + Send {
        Self::capture(self, runner_id, run_id, request, now)
    }

    fn record_tool_calls(
        &self,
        runner_id: &Uuid7,
        run_id: &str,
        request: &ToolCallRecordsRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<ToolCallRecordsStored>> + Send {
        Self::record_tool_calls(self, runner_id, run_id, request, now)
    }

    fn standing(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        fencing_token: u64,
        peer: Option<&Uuid7>,
    ) -> impl Future<Output = afd_fleet::Result<Standing>> + Send {
        Self::standing_with_peer(self, runner_id, run_id, fencing_token, peer)
    }

    fn message(
        &self,
        standing: &Standing,
        request: &MessageRequest<'_>,
        channel: Option<&afd_app::slack::ChannelTarget>,
    ) -> impl Future<Output = afd_fleet::Result<Interim>> + Send {
        Self::message_for_standing(self, standing, request, channel)
    }

    fn notify(
        &self,
        standing: &Standing,
        request: &NotifyRequest<'_>,
    ) -> impl Future<Output = afd_fleet::Result<NotifyDelivered>> + Send {
        Self::notify(self, standing, request)
    }

    fn replayed_effect(
        &self,
        standing: &Standing,
        effect: Effect<'_>,
    ) -> impl Future<Output = afd_fleet::Result<Option<String>>> + Send {
        Self::replayed_effect(self, standing, effect)
    }

    fn claim_effect(
        &self,
        standing: &Standing,
        effect: Effect<'_>,
    ) -> impl Future<Output = afd_fleet::Result<Claim>> + Send {
        Self::claim_effect(self, standing, effect)
    }

    fn masked(
        &self,
        standing: &Standing,
        text: &str,
    ) -> impl Future<Output = afd_fleet::Result<String>> + Send {
        Self::masked(self, standing, text)
    }

    fn sender(
        &self,
        standing: &Standing,
        target: &Uuid7,
        intent: FleetSteerIntent,
        text: &str,
    ) -> impl Future<Output = afd_fleet::Result<SteerSender>> + Send {
        Self::sender(self, standing, target, intent, text)
    }

    fn request_access(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        request: &garde::Valid<AccessRequest<'_>>,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<AccessAsked>> + Send {
        Self::request_access(self, runner_id, run_id, request, now)
    }

    fn add_trigger(
        &self,
        standing: &Standing,
        item_id: &Uuid7,
        request: &TriggerAddRequest<'_>,
        guard: &WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<TriggerRow>> + Send {
        Self::add_trigger(self, standing, item_id, request, guard)
    }

    fn triggers(
        &self,
        standing: &Standing,
    ) -> impl Future<Output = afd_fleet::Result<Vec<TriggerRow>>> + Send {
        Self::triggers(self, standing)
    }

    fn remove_trigger(
        &self,
        standing: &Standing,
        trigger: &Uuid7,
        guard: &WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<bool>> + Send {
        Self::remove_trigger(self, standing, trigger, guard)
    }

    fn define_subagent_role(
        &self,
        standing: &Standing,
        role: NewSubagentRole<'_>,
        guard: &WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<DefinedRole>> + Send {
        self.runs.define_subagent_role(standing, role, guard, now)
    }

    fn invoke_subagent(
        &self,
        standing: &Standing,
        request: InvokeSubagent<'_>,
        guard: &WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<SpawnedSubagent>> + Send {
        self.runs.invoke_subagent(standing, request, guard, now)
    }

    fn send_subagent_message(
        &self,
        standing: &Standing,
        request: SendSubagentMessage<'_>,
        guard: &WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<DeliveredMessage>> + Send {
        self.runs
            .send_subagent_message(standing, request, guard, now)
    }

    fn list_tree_subagents(
        &self,
        standing: &Standing,
        walk: &Walk,
    ) -> impl Future<Output = afd_fleet::Result<Walked<SubagentRow>>> + Send {
        self.runs.list_tree_subagents(standing, walk)
    }

    fn kill_subagents(
        &self,
        standing: &Standing,
        target_ids: &[Uuid7],
        guard: &WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<KillOutcome>> + Send {
        self.runs.kill_subagents(standing, target_ids, guard)
    }

    fn kill_all_subagents(
        &self,
        standing: &Standing,
        guard: &WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<KillOutcome>> + Send {
        self.runs.kill_all_subagents(standing, guard)
    }
}
