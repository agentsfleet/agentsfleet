//! Live-delegated subagent and runner-stream helpers for [`super::stubs_runner::NoWork`].

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::web::{ExtractResponse, SearchResponse};
use afd_api_runner::services::RunPlane;
use jiff::Timestamp;

use super::stubs_runner::NoWork;

impl NoWork {
    /// A plane backed by a live `RunService` over test Postgres.
    pub(crate) fn live(service: afd_fleet::run::RunService) -> Self {
        Self {
            live: Some(Arc::new(service)),
            ..Self::default()
        }
    }

    /// A plane whose load, capture, recall and mint answer `refusal`.
    pub(crate) fn refusing(refusal: fn() -> afd_fleet::Error) -> Self {
        Self {
            refusal: Some(refusal),
            ..Self::default()
        }
    }

    /// A plane whose mint hands back `token`, expiring at `expires_at`.
    pub(crate) fn minting(token: &'static str, expires_at: Timestamp) -> Self {
        Self {
            minted: Some((token, expires_at)),
            ..Self::default()
        }
    }

    /// The successful replies the web handlers forward to the runner.
    pub(crate) fn answering_web(search: SearchResponse, extract: ExtractResponse) -> Self {
        Self {
            web: Some(Arc::new((search, extract))),
            ..Self::default()
        }
    }

    pub(super) fn web_reply<T>(
        &self,
        select: impl FnOnce(&(SearchResponse, ExtractResponse)) -> T,
    ) -> afd_fleet::Result<T> {
        self.web
            .as_deref()
            .map(select)
            .ok_or_else(self.refusal.unwrap_or(afd_fleet::Error::run_not_found))
    }

    pub(super) async fn live_standing(
        live: Option<Arc<afd_fleet::run::RunService>>,
        refusal: Option<fn() -> afd_fleet::Error>,
        runner_id: &Uuid7,
        run_id: Uuid7,
        fencing_token: u64,
    ) -> afd_fleet::Result<afd_fleet::run::Standing> {
        match live {
            Some(service) => service.standing(runner_id, run_id, fencing_token).await,
            None => Err(refusal.map_or_else(afd_fleet::Error::run_not_found, |f| f())),
        }
    }

    pub(super) async fn live_replayed_effect(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        effect: afd_fleet::run::effect::Effect<'_>,
    ) -> afd_fleet::Result<Option<String>> {
        match live {
            Some(service) => service.replayed_effect(standing, effect).await,
            None => Ok(None),
        }
    }

    pub(super) fn owned_message(
        request: &af_wire::message_verb::MessageRequest<'_>,
    ) -> af_wire::message_verb::MessageRequest<'static> {
        af_wire::message_verb::MessageRequest {
            fencing_token: request.fencing_token,
            item_id: request.item_id.clone().into_owned().into(),
            call_number: request.call_number,
            text: request.text.clone().into_owned().into(),
            channel: request
                .channel
                .as_deref()
                .map(str::to_owned)
                .map(Into::into),
        }
    }

    pub(super) async fn live_message(
        live: Option<Arc<afd_fleet::run::RunService>>,
        runner_id: Uuid7,
        run_id: Uuid7,
        request: af_wire::message_verb::MessageRequest<'static>,
        channel: Option<afd_connector::slack::ChannelTarget>,
    ) -> afd_fleet::Result<afd_outbound::Interim> {
        match live {
            Some(service) => {
                service
                    .message(&runner_id, run_id, &request, channel.as_ref())
                    .await
            }
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_claim_effect(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        effect: afd_fleet::run::effect::Effect<'_>,
    ) -> afd_fleet::Result<afd_fleet::run::effect::Claim> {
        match live {
            Some(service) => service.claim_effect(standing, effect).await,
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_masked(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        text: &str,
    ) -> afd_fleet::Result<String> {
        match live {
            Some(service) => service.masked(standing, text).await,
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_notify(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: afd_fleet::run::Standing,
        owned: af_wire::notify::NotifyRequest<'static>,
    ) -> afd_fleet::Result<afd_fleet::run::notify::NotifyDelivered> {
        match live {
            Some(service) => RunPlane::notify(service.as_ref(), &standing, &owned).await,
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_define_subagent(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        role: afd_fleet::subagent::NewSubagentRole<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> afd_fleet::Result<afd_fleet::subagent::DefinedRole> {
        match live {
            Some(service) => {
                RunPlane::define_subagent_role(service.as_ref(), standing, role, guard, now).await
            }
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_invoke_subagent(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        request: afd_fleet::subagent::InvokeSubagent<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> afd_fleet::Result<afd_fleet::subagent::SpawnedSubagent> {
        match live {
            Some(service) => {
                RunPlane::invoke_subagent(service.as_ref(), standing, request, guard, now).await
            }
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_send_subagent(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        request: afd_fleet::subagent::SendSubagentMessage<'_>,
        guard: &afd_fleet::run::write_fence::WriteFence,
        now: Timestamp,
    ) -> afd_fleet::Result<afd_fleet::subagent::DeliveredMessage> {
        match live {
            Some(service) => {
                RunPlane::send_subagent_message(service.as_ref(), standing, request, guard, now)
                    .await
            }
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_list_subagents(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        walk: &af_core::paging::Walk,
    ) -> afd_fleet::Result<af_core::paging::Walked<afd_fleet::subagent::SubagentRow>> {
        match live {
            Some(service) => RunPlane::list_tree_subagents(service.as_ref(), standing, walk).await,
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_kill_subagents(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        target_ids: &[Uuid7],
        guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> afd_fleet::Result<afd_fleet::subagent::KillOutcome> {
        match live {
            Some(service) => {
                RunPlane::kill_subagents(service.as_ref(), standing, target_ids, guard).await
            }
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }

    pub(super) async fn live_kill_all_subagents(
        live: Option<Arc<afd_fleet::run::RunService>>,
        standing: &afd_fleet::run::Standing,
        guard: &afd_fleet::run::write_fence::WriteFence,
    ) -> afd_fleet::Result<afd_fleet::subagent::KillOutcome> {
        match live {
            Some(service) => RunPlane::kill_all_subagents(service.as_ref(), standing, guard).await,
            None => Err(afd_fleet::Error::run_not_found()),
        }
    }
}

impl afd_http::services::RunnerStreams for NoWork {
    fn open(
        &self,
        _runner: afd_auth::principal::Runner,
        _request: axum::extract::Request,
    ) -> impl Future<Output = axum::response::Response> {
        use axum::response::IntoResponse as _;
        std::future::ready(
            afd_http::envelope::ProblemResponse::new(
                af_core::error_code::INTERNAL_OPERATION_FAILED,
                "This router fixture has no native runner connection.",
                afd_http::request_id::RequestId::mint(),
            )
            .into_response(),
        )
    }
}
