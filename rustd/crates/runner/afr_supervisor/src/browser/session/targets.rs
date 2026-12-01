//! A paused target is released only after interception acknowledges enablement.

use chromiumoxide_cdp::cdp::browser_protocol::{fetch, target};
use chromiumoxide_cdp::cdp::js_protocol::runtime;
use chromiumoxide_types::Response;
use guffbolt::tools::Refusal;

use super::{Session, closed, invalid_message, unavailable};

#[derive(Debug)]
pub(super) enum Pending {
    Ack,
    WatchChildren(String),
    Resume(String),
}

pub(super) const fn auto_attach() -> target::SetAutoAttachParams {
    target::SetAutoAttachParams {
        auto_attach: true,
        wait_for_debugger_on_start: true,
        flatten: Some(true),
        filter: None,
    }
}

impl Session<'_> {
    pub(super) async fn attached(&mut self, data: serde_json::Value) -> Result<(), Refusal> {
        let event: target::EventAttachedToTarget =
            serde_json::from_value(data).map_err(|error| invalid_message(&error))?;
        let session = event.session_id.as_ref();
        if event.target_info.r#type == "page" {
            if self.page.is_some() {
                // The tool's references and input always address one tab.
                let command = target::CloseTargetParams::new(event.target_info.target_id);
                return self.send(None, command, Pending::Ack).await;
            }
            if event.target_info.url != "about:blank" {
                return Err(unavailable("The browser started with an unexpected page."));
            }
            self.page = Some(session.to_owned());
        }
        self.send(
            Some(session),
            fetch::EnableParams::default(),
            Pending::WatchChildren(session.to_owned()),
        )
        .await
    }

    pub(super) fn detached(&self, data: serde_json::Value) -> Result<(), Refusal> {
        let event: target::EventDetachedFromTarget =
            serde_json::from_value(data).map_err(|error| invalid_message(&error))?;
        if self.page.as_deref() == Some(event.session_id.as_ref()) {
            return Err(Self::page_closed());
        }
        Ok(())
    }

    pub(super) async fn acknowledged(&mut self, reply: Response) -> Result<(), Refusal> {
        let pending = self.pending.remove(&reply.id).ok_or_else(closed)?;
        if let Some(error) = reply.error {
            tracing::debug!(
                code = error.code,
                "DevTools refused to enforce a target's request rules"
            );
            return Err(unavailable(
                "The browser could not apply the request rules.",
            ));
        }
        match pending {
            Pending::Ack => Ok(()),
            Pending::WatchChildren(session) => {
                self.send(
                    Some(&session),
                    auto_attach(),
                    Pending::Resume(session.clone()),
                )
                .await
            }
            Pending::Resume(session) => {
                self.send(
                    Some(&session),
                    runtime::RunIfWaitingForDebuggerParams::default(),
                    Pending::Ack,
                )
                .await
            }
        }
    }
}
