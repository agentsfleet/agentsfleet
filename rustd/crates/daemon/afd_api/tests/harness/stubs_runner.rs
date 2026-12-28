//! The runner plane's stub: a run plane that by default answers no-work.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::web::{ExtractResponse, SearchResponse};
use afd_api_runner::services::RunPlane;
use jiff::Timestamp;

/// A run plane that by default answers no-work.
///
/// The production plane holds a bus connection beside its stores, and these
/// suites should not build one: what they prove is the router's guard, scope
/// and refusal matrix, which is decided BEFORE any verb runs. A stub that answers each verb the same way keeps that boundary honest,
/// because a suite here cannot accidentally start asserting on run
/// behaviour that belongs to `afd_fleet`'s own integration lane.
///
/// [`NoWork::refusing`] makes the memory verbs and the mint answer one chosen
/// refusal instead, for a suite that proves how a route RENDERS a refusal the
/// plane decided: the status and `current_state` are the handler's, not the
/// stub's.
#[derive(Debug, Clone, Default)]
pub(crate) struct NoWork {
    pub(super) refusal: Option<fn() -> afd_fleet::Error>,
    pub(super) minted: Option<(&'static str, Timestamp)>,
    pub(super) web: Option<Arc<(SearchResponse, ExtractResponse)>>,
    pub(super) live: Option<Arc<afd_fleet::run::RunService>>,
}

impl NoWork {
    /// The chosen refusal, when there is one; `Ok` lets the verb answer as
    /// a plane with no work would.
    fn refused(&self) -> afd_fleet::Result<()> {
        self.refusal.map_or(Ok(()), |refusal| Err(refusal()))
    }
}

impl RunPlane for NoWork {
    fn web_search(
        &self,
        _runner: &Uuid7,
        _run: Uuid7,
        _request: &garde::Valid<af_wire::web::SearchRequest>,
        _deadline: tokio::time::Instant,
    ) -> impl Future<Output = afd_fleet::Result<SearchResponse>> + Send {
        std::future::ready(self.web_reply(|(search, _)| search.clone()))
    }

    fn web_extract(
        &self,
        _runner: &Uuid7,
        _run: Uuid7,
        _request: &garde::Valid<af_wire::web::ExtractRequest>,
        _deadline: tokio::time::Instant,
    ) -> impl Future<Output = afd_fleet::Result<ExtractResponse>> + Send {
        std::future::ready(self.web_reply(|(_, extract)| extract.clone()))
    }

    /// Mints nothing, and says so with the code a deployment holding no
    /// platform credential answers, unless built with [`NoWork::refusing`].
    ///
    /// A REFUSAL where the other verbs here answer `Ok`, and the asymmetry is
    /// the verb's: `mint` has no success this suite could assert without a
    /// vault row, a grant and a vendor, so an `Ok` here would have to invent a
    /// token. `UZ-CRED-002` is the honest answer for a plane with no platform
    /// credentials in it — the same one production gives — and it still proves
    /// what these suites are for: that an authenticated runner REACHES the
    /// handler and an unauthenticated one does not.
    fn mint(
        &self,
        runner_id: &Uuid7,
        request: &af_wire::credentials::MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_credential::credential::Minted>> + Send {
        let live = self.live.clone();
        let minted = self.minted;
        let refusal = self.refusal;
        async move {
            if let Some(service) = live {
                return service.mint(runner_id, request, now).await;
            }
            if let Some((token, expires_at)) = minted {
                return Ok(afd_credential::credential::Minted {
                    token: token.to_owned().into(),
                    expires_at,
                    rotated_refresh_token: None,
                    edits_workflows: false,
                });
            }
            let refusal = refusal.unwrap_or(afd_fleet::Error::mint_unconfigured);
            Err(refusal())
        }
    }

    /// Loads nothing, which is what a fleet that has never run remembers.
    ///
    /// An empty window is a real answer, not a stand-in: a first run seeds from
    /// exactly this.
    fn load(
        &self,
        _runner_id: &Uuid7,
        _run_id: &Uuid7,
    ) -> impl Future<Output = afd_fleet::Result<af_wire::memory::MemoryLoadResponse<'static>>> + Send
    {
        std::future::ready(
            self.refused()
                .map(|()| af_wire::memory::MemoryLoadResponse {
                    memory: Vec::new(),
                    shared: Vec::new(),
                    publish: false,
                }),
        )
    }

    /// Stores nothing and says so, as a fleet that has never run kept nothing.
    fn capture(
        &self,
        _runner_id: &Uuid7,
        _run_id: &Uuid7,
        _request: &af_wire::memory::MemoryPushRequest<'_>,
        _now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_memory::Captured>> + Send {
        std::future::ready(self.refused().map(|()| afd_memory::Captured::default()))
    }

    /// Finds nothing, which is what a fleet that has never run remembers.
    fn recall(
        &self,
        _runner_id: &Uuid7,
        _run_id: &Uuid7,
        _request: &af_wire::memory::MemoryRecallRequest<'_>,
    ) -> impl Future<Output = afd_fleet::Result<af_wire::memory::MemoryRecallResponse<'static>>> + Send
    {
        std::future::ready(
            self.refused()
                .map(|()| af_wire::memory::MemoryRecallResponse {
                    memory: Vec::new(),
                    shared: Vec::new(),
                }),
        )
    }

    /// Keeps every record a post carries, which is what a plane with room
    /// for all of them would do.
    fn record_tool_calls(
        &self,
        _runner_id: &Uuid7,
        _run_id: &str,
        request: &af_wire::tool_detail::ToolCallRecordsRequest<'_>,
        _now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<af_wire::tool_detail::ToolCallRecordsStored>> + Send
    {
        std::future::ready(Ok(af_wire::tool_detail::ToolCallRecordsStored {
            stored_count: request.calls.len(),
            skipped_count: 0,
        }))
    }

    /// Holds no run unless backed by a live `RunService`.
    fn standing(
        &self,
        runner_id: &Uuid7,
        run_id: Uuid7,
        fencing_token: u64,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::run::Standing>> + Send {
        Self::live_standing(
            self.live.clone(),
            self.refusal,
            runner_id,
            run_id,
            fencing_token,
        )
    }

    /// Forwards to a live `RunService` when mounted, otherwise refuses.
    fn message(
        &self,
        standing: &afd_fleet::run::Standing,
        request: &af_wire::message_verb::MessageRequest<'_>,
        channel: Option<&afd_app::slack::ChannelTarget>,
    ) -> impl Future<Output = afd_fleet::Result<afd_outbound::Interim>> + Send {
        let (live, standing, req, ch) = (
            self.live.clone(),
            standing.clone(),
            Self::owned_message(request),
            channel.cloned(),
        );
        async move {
            match live {
                Some(s) => s.message_for_standing(&standing, &req, ch.as_ref()).await,
                None => Err(afd_fleet::Error::run_not_found()),
            }
        }
    }

    /// Forwards to a live `RunService` when mounted, otherwise refuses with `run_not_found`.
    fn notify(
        &self,
        standing: &afd_fleet::run::Standing,
        request: &af_wire::notify::NotifyRequest<'_>,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::run::notify::NotifyDelivered>> + Send
    {
        let owned = af_wire::notify::NotifyRequest {
            fencing_token: request.fencing_token,
            item_id: request.item_id.clone().into_owned().into(),
            call_number: request.call_number,
            message: request.message.clone().into_owned().into(),
            title: request.title.as_deref().map(str::to_owned).map(Into::into),
            priority: request.priority,
        };
        Self::live_notify(self.live.clone(), standing.clone(), owned)
    }

    /// Refused unless backed by a live `RunService`.
    fn replayed_effect(
        &self,
        standing: &afd_fleet::run::Standing,
        effect: afd_fleet::run::effect::Effect<'_>,
    ) -> impl Future<Output = afd_fleet::Result<Option<String>>> + Send {
        Self::live_replayed_effect(self.live.clone(), standing, effect)
    }

    /// Refused unless backed by a live `RunService`.
    fn claim_effect(
        &self,
        standing: &afd_fleet::run::Standing,
        effect: afd_fleet::run::effect::Effect<'_>,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::run::effect::Claim>> + Send {
        Self::live_claim_effect(self.live.clone(), standing, effect)
    }

    /// Refused unless backed by a live `RunService`.
    fn masked(
        &self,
        standing: &afd_fleet::run::Standing,
        text: &str,
    ) -> impl Future<Output = afd_fleet::Result<String>> + Send {
        Self::live_masked(self.live.clone(), standing, text)
    }

    /// Refused for the reason [`NoWork::standing`] is.
    fn sender(
        &self,
        _standing: &afd_fleet::run::Standing,
        _text: &str,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::run::message::SteerSender>> + Send {
        std::future::ready(Err(afd_fleet::Error::run_not_found()))
    }

    /// Refused for the reason [`NoWork::standing`] is.
    fn request_access(
        &self,
        _runner_id: &Uuid7,
        _run_id: Uuid7,
        _request: &garde::Valid<af_wire::access_verb::AccessRequest<'_>>,
        _now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::run::access::AccessAsked>> + Send {
        let answer = self
            .refused()
            .and_then(|()| Err(afd_fleet::Error::run_not_found()));
        std::future::ready(answer)
    }

    /// Refused for the reason [`NoWork::standing`] is.
    fn add_trigger(
        &self,
        _standing: &afd_fleet::run::Standing,
        _item_id: &Uuid7,
        _request: &af_wire::trigger_verb::TriggerAddRequest<'_>,
        _guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<afd_ingress::trigger::TriggerRow>> + Send {
        std::future::ready(Err(afd_fleet::Error::run_not_found()))
    }

    /// Refused for the reason [`NoWork::standing`] is.
    fn triggers(
        &self,
        _standing: &afd_fleet::run::Standing,
    ) -> impl Future<Output = afd_fleet::Result<Vec<afd_ingress::trigger::TriggerRow>>> + Send {
        std::future::ready(Err(afd_fleet::Error::run_not_found()))
    }

    /// Refused for the reason [`NoWork::standing`] is.
    fn remove_trigger(
        &self,
        _standing: &afd_fleet::run::Standing,
        _trigger: &Uuid7,
        _guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<bool>> + Send {
        std::future::ready(Err(afd_fleet::Error::run_not_found()))
    }

    fn define_subagent_role(
        &self,
        standing: &afd_fleet::run::Standing,
        role: afd_fleet::subagent::NewSubagentRole<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::subagent::DefinedRole>> + Send {
        Self::live_define_subagent(self.live.clone(), standing, role, guard, now)
    }

    fn invoke_subagent(
        &self,
        standing: &afd_fleet::run::Standing,
        request: afd_fleet::subagent::InvokeSubagent<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::subagent::SpawnedSubagent>> + Send {
        Self::live_invoke_subagent(self.live.clone(), standing, request, guard, now)
    }

    fn send_subagent_message(
        &self,
        standing: &afd_fleet::run::Standing,
        request: afd_fleet::subagent::SendSubagentMessage<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::subagent::DeliveredMessage>> + Send {
        Self::live_send_subagent(self.live.clone(), standing, request, guard, now)
    }

    fn list_tree_subagents(
        &self,
        standing: &afd_fleet::run::Standing,
        walk: &af_core::paging::Walk,
    ) -> impl Future<
        Output = afd_fleet::Result<af_core::paging::Walked<afd_fleet::subagent::SubagentRow>>,
    > + Send {
        Self::live_list_subagents(self.live.clone(), standing, walk)
    }

    fn kill_subagents(
        &self,
        standing: &afd_fleet::run::Standing,
        target_ids: &[Uuid7],
        guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::subagent::KillOutcome>> + Send {
        Self::live_kill_subagents(self.live.clone(), standing, target_ids, guard)
    }

    fn kill_all_subagents(
        &self,
        standing: &afd_fleet::run::Standing,
        guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> impl Future<Output = afd_fleet::Result<afd_fleet::subagent::KillOutcome>> + Send {
        Self::live_kill_all_subagents(self.live.clone(), standing, guard)
    }
}
