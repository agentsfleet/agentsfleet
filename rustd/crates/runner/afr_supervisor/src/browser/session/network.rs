//! Admission uses every paused request's actual URL, method and body.

use afr_engine::Allowlist;
use afr_guest_client::GuestAgent;
use afr_tools::{BrowserHost, ToolErrorCode, check_browser_request};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide_cdp::cdp::browser_protocol::{fetch, network};
use guffbolt::tools::Refusal;

use super::{Event, Session, invalid_message, targets::Pending, unavailable};

impl Session<'_> {
    pub(super) async fn paused(
        &mut self,
        agent: &dyn GuestAgent,
        event: Event,
    ) -> Result<(), Refusal> {
        let session = event
            .session
            .as_deref()
            .ok_or_else(|| unavailable("The browser lost the request's page."))?;
        let paused: fetch::EventRequestPaused =
            serde_json::from_value(event.params).map_err(|error| invalid_message(&error))?;
        let outcome = match body(&paused.request) {
            Ok(body) => {
                self.check(agent, paused.request.method, paused.request.url, body)
                    .await
            }
            Err(refused) => Err(refused),
        };
        match outcome {
            Ok(()) => {
                self.send(
                    Some(session),
                    fetch::ContinueRequestParams::new(paused.request_id),
                    Pending::Ack,
                )
                .await
            }
            Err(refused) => {
                if paused.resource_type == network::ResourceType::Document
                    && self.page.as_deref() == Some(session)
                    && self.frame.as_ref() == Some(&paused.frame_id)
                {
                    self.document_refusal = Some(refused);
                }
                self.send(
                    Some(session),
                    fetch::FailRequestParams::new(
                        paused.request_id,
                        network::ErrorReason::BlockedByClient,
                    ),
                    Pending::Ack,
                )
                .await
            }
        }
    }

    pub(in crate::browser) async fn check(
        &mut self,
        agent: &dyn GuestAgent,
        method: String,
        url: String,
        body: Option<String>,
    ) -> Result<(), Refusal> {
        let host =
            check_browser_request(&mut self.egress, self.resolver, method, url, body).await?;
        if let Some(host) = host {
            self.bind(agent, host).await?;
        }
        Ok(())
    }

    async fn bind(&mut self, agent: &dyn GuestAgent, mut host: BrowserHost) -> Result<(), Refusal> {
        host.addresses.sort_unstable();
        host.addresses.dedup();
        if self.hosts.get(&host.name) == Some(&host.addresses) {
            return Ok(());
        }
        let mut names = self.hosts.clone();
        names.insert(host.name, host.addresses);
        let entries = names
            .iter()
            .flat_map(|(name, addresses)| addresses.iter().map(|address| (name.clone(), *address)))
            .collect();
        let map = Allowlist::new(entries).map_err(|error| {
            tracing::debug!(%error, "could not build the browser's hosts map");
            unavailable("The browser could not set the destination address.")
        })?;
        agent.hosts(&map.hosts_file()).await.map_err(|error| {
            tracing::debug!(
                code = error.code().as_str(),
                "could not set the guest's hosts map"
            );
            unavailable("The browser could not set the destination address.")
        })?;
        self.hosts = names;
        Ok(())
    }
}

fn body(request: &network::Request) -> Result<Option<String>, Refusal> {
    let missing = || {
        Refusal::new(
            ToolErrorCode::RequestPolicyNotAllowed.into(),
            "The browser could not read the full request body for the policy check.",
        )
    };
    let Some(entries) = &request.post_data_entries else {
        return if request.has_post_data == Some(true) {
            Err(missing())
        } else {
            Ok(None)
        };
    };
    let mut decoded = Vec::new();
    for entry in entries {
        let bytes = entry.bytes.as_ref().ok_or_else(missing)?;
        STANDARD
            .decode_vec::<&str>(bytes.as_ref(), &mut decoded)
            .map_err(|error| {
                tracing::debug!(%error, "invalid encoding for a browser request body");
                missing()
            })?;
    }
    String::from_utf8(decoded).map(Some).map_err(|error| {
        tracing::debug!(
            valid_up_to = error.utf8_error().valid_up_to(),
            "invalid text in a browser request body"
        );
        missing()
    })
}
