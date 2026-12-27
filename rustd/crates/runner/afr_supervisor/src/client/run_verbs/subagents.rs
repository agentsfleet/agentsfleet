//! Runner HTTP client verbs for cross-turn asynchronous subagents.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::paths;
use af_wire::subagent_verb::{
    SubagentDefineRequest, SubagentInvokeRequest, SubagentMessageRequest,
};
use afr_tools::SubagentCall;

use super::{Page, fenced, member, minted};
use crate::client::{Body, ControlPlane, Verb, run_path};
use crate::error::Result;

impl ControlPlane {
    /// Sends one cross-turn async subagent call for `run_id`, fenced by `fencing_token`.
    ///
    /// Mutating operations mint one `UUIDv7` `operation_id` and retry transient
    /// transport blips idempotently through [`Self::once`].
    ///
    /// # Errors
    /// Returns a daemon refusal or transport failure.
    pub(crate) async fn subagents(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        call: SubagentCall<'_>,
    ) -> Result<Body> {
        let collection = run_path(run_id, paths::RUN_SUBAGENTS_SUFFIX);
        match call {
            SubagentCall::Define {
                call_number,
                name,
                description,
                system_prompt,
            } => {
                let operation_id = minted()?;
                let body = SubagentDefineRequest {
                    fencing_token,
                    operation_id: Cow::Borrowed(operation_id.as_str()),
                    call_number,
                    name: Cow::Borrowed(name),
                    description: Cow::Borrowed(description),
                    system_prompt: Cow::Borrowed(system_prompt),
                };
                let path = run_path(run_id, paths::RUN_SUBAGENT_ROLES_SUFFIX);
                self.once(Verb::SubagentDefine, path, &body).await
            }
            SubagentCall::Invoke {
                call_number,
                type_name,
                role,
                prompt,
                model,
                workspace,
            } => {
                let operation_id = minted()?;
                let body = SubagentInvokeRequest {
                    fencing_token,
                    operation_id: Cow::Borrowed(operation_id.as_str()),
                    call_number,
                    type_name: type_name.map(Cow::Borrowed),
                    role: Cow::Borrowed(role),
                    prompt: Cow::Borrowed(prompt),
                    model: model.map(Cow::Borrowed),
                    workspace,
                };
                self.once(Verb::SubagentInvoke, collection, &body).await
            }
            SubagentCall::SendMessage {
                call_number,
                recipient_lane_id,
                message,
            } => {
                let operation_id = minted()?;
                let body = SubagentMessageRequest {
                    fencing_token,
                    operation_id: Cow::Borrowed(operation_id.as_str()),
                    call_number,
                    recipient_lane_id: Cow::Borrowed(recipient_lane_id.as_str()),
                    message: Cow::Borrowed(message),
                };
                let path = Cow::Owned(format!("{collection}/{}", paths::RUN_MESSAGES_SUFFIX));
                self.once(Verb::SubagentMessage, path, &body).await
            }
            SubagentCall::List { starting_after } => {
                let path = fenced(&collection, fencing_token, Page::after(starting_after));
                self.retrying(|| self.send(Verb::SubagentList, path.clone(), None))
                    .await
            }
            SubagentCall::Kill { child_id } => {
                let path = member(&collection, child_id, None);
                let path = fenced(&path, fencing_token, Page::default());
                self.retrying(|| self.send(Verb::SubagentKill, path.clone(), None))
                    .await
            }
            SubagentCall::KillAll => {
                let path = fenced(&collection, fencing_token, Page::default());
                self.retrying(|| self.send(Verb::SubagentKillAll, path.clone(), None))
                    .await
            }
        }
    }
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
