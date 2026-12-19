//! One `DevTools` connection and the page it controls.

mod network;
mod targets;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;

use af_egress::{Egress, Resolve};
use afr_guest_client::GuestAgent;
use chromiumoxide_cdp::cdp::browser_protocol::{dom, fetch, network as cdp_network, page, target};
use chromiumoxide_types::{CallId, Command, Message};
use guffbolt::tools::Refusal;

use super::peer::{Event, Peer, invalid_message, response};
use super::{closed, unavailable};

#[derive(Debug)]
pub(super) struct Session<'run> {
    pub(super) page: Option<String>,
    peer: Peer,
    pending: HashMap<CallId, targets::Pending>,
    pub(super) frame: Option<page::FrameId>,
    pub(super) loading: bool,
    pub(super) document: u64,
    pub(super) document_refusal: Option<Refusal>,
    pub(super) refs: HashMap<String, dom::BackendNodeId>,
    egress: Egress<'run>,
    resolver: &'run dyn Resolve,
    hosts: BTreeMap<String, Vec<Ipv4Addr>>,
}

impl<'run> Session<'run> {
    pub(super) async fn start(
        peer: Peer,
        egress: Egress<'run>,
        resolver: &'run dyn Resolve,
        agent: &dyn GuestAgent,
    ) -> Result<Self, Refusal> {
        let mut session = Self {
            peer,
            egress,
            resolver,
            page: None,
            pending: HashMap::new(),
            frame: None,
            loading: false,
            document: 0,
            document_refusal: None,
            refs: HashMap::new(),
            hosts: BTreeMap::new(),
        };
        session.execute(agent, None, targets::auto_attach()).await?;
        while session.page.is_none() || !session.pending.is_empty() {
            session.pump(agent).await?;
        }
        session
            .on_page(agent, page::EnableParams::default())
            .await?;
        session.on_page(agent, dom::EnableParams::default()).await?;
        session
            .on_page(agent, cdp_network::SetBypassServiceWorkerParams::new(true))
            .await?;
        let tree = session
            .on_page(agent, page::GetFrameTreeParams::default())
            .await?;
        session.frame = Some(tree.frame_tree.frame.id);
        Ok(session)
    }

    pub(super) async fn on_page<C: Command>(
        &mut self,
        agent: &dyn GuestAgent,
        command: C,
    ) -> Result<C::Response, Refusal> {
        let page = self.page.clone().ok_or_else(closed)?;
        self.execute(agent, Some(&page), command).await
    }

    async fn execute<C: Command>(
        &mut self,
        agent: &dyn GuestAgent,
        session: Option<&str>,
        command: C,
    ) -> Result<C::Response, Refusal> {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let waiting = self.peer.send(session, command).await?;
            loop {
                match self.peer.next().await? {
                    Message::Response(message) if message.id == waiting => {
                        return response::<C>(message);
                    }
                    message => self.dispatch(agent, message).await?,
                }
            }
        })
        .await
        .map_err(|_elapsed| unavailable("The browser did not answer in time."))?
    }

    async fn send<C: Command>(
        &mut self,
        session: Option<&str>,
        command: C,
        pending: targets::Pending,
    ) -> Result<(), Refusal> {
        let id = self.peer.send(session, command).await?;
        self.pending.insert(id, pending);
        Ok(())
    }

    pub(super) async fn pump(&mut self, agent: &dyn GuestAgent) -> Result<(), Refusal> {
        let message = self.peer.next().await?;
        self.dispatch(agent, message).await
    }

    async fn dispatch(
        &mut self,
        agent: &dyn GuestAgent,
        message: Message<Event>,
    ) -> Result<(), Refusal> {
        match message {
            Message::Response(reply) => self.acknowledged(reply).await,
            Message::Event(event) => self.event(agent, event).await,
        }
    }

    async fn event(&mut self, agent: &dyn GuestAgent, event: Event) -> Result<(), Refusal> {
        match event.method.as_str() {
            fetch::EventRequestPaused::IDENTIFIER => self.paused(agent, event).await?,
            target::EventAttachedToTarget::IDENTIFIER => self.attached(event.params).await?,
            target::EventDetachedFromTarget::IDENTIFIER => self.detached(event.params)?,
            _ if self.page.as_ref() == event.session.as_ref() => self.page_event(event)?,
            _ => {}
        }
        Ok(())
    }

    fn page_event(&mut self, event: Event) -> Result<(), Refusal> {
        match event.method.as_str() {
            page::EventFrameStartedLoading::IDENTIFIER => {
                let loading: page::EventFrameStartedLoading = serde_json::from_value(event.params)
                    .map_err(|error| invalid_message(&error))?;
                if self.frame.as_ref() == Some(&loading.frame_id) {
                    self.loading = true;
                    self.refs.clear();
                }
            }
            page::EventFrameStoppedLoading::IDENTIFIER => {
                let loaded: page::EventFrameStoppedLoading =
                    serde_json::from_value(event.params)
                        .map_err(|error| invalid_message(&error))?;
                if self.frame.as_ref() == Some(&loaded.frame_id) {
                    self.loading = false;
                }
            }
            page::EventFrameNavigated::IDENTIFIER => {
                let navigated: page::EventFrameNavigated = serde_json::from_value(event.params)
                    .map_err(|error| invalid_message(&error))?;
                if navigated.frame.parent_id.is_none() {
                    self.frame = Some(navigated.frame.id);
                    self.document = self.document.wrapping_add(1);
                }
                self.refs.clear();
            }
            page::EventNavigatedWithinDocument::IDENTIFIER => {
                let navigated: page::EventNavigatedWithinDocument =
                    serde_json::from_value(event.params)
                        .map_err(|error| invalid_message(&error))?;
                if self.frame.as_ref() == Some(&navigated.frame_id) {
                    self.document = self.document.wrapping_add(1);
                }
                self.refs.clear();
            }
            dom::EventDocumentUpdated::IDENTIFIER => {
                self.refs.clear();
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn settled(&mut self, agent: &dyn GuestAgent) -> Result<(), Refusal> {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while self.loading || !self.pending.is_empty() {
                self.pump(agent).await?;
            }
            Ok::<(), Refusal>(())
        })
        .await
        .map_err(|_elapsed| unavailable("The browser page did not finish loading in time."))??;
        self.document_refusal.take().map_or(Ok(()), Err)
    }

    fn page_closed() -> Refusal {
        unavailable("The page closed.")
    }
}
