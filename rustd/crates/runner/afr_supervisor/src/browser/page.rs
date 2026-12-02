//! Browser input addresses elements in the current snapshot.

use af_guest_wire::timing::CALL_DEADLINE;
use afr_guest_client::GuestAgent;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use chromiumoxide_cdp::cdp::browser_protocol::{dom, input, page};
use chromiumoxide_cdp::cdp::js_protocol::runtime;
use guffbolt::tools::browser::{Action, Direction, Snapshot};
use guffbolt::tools::{Refusal, code};

use super::{session::Session, stale, unavailable};

// Whether this exact element's uncancelled click starts a page navigation.
const CLICK: &str = r"function () {
    if (!this.isConnected) return null;
    let click;
    const remember = event => { click = event; };
    this.addEventListener('click', remember, {capture: true, once: true});
    this.click();
    this.removeEventListener('click', remember, true);
    const link = this.closest('a[href]');
    return !!(link && click && !click.defaultPrevented && !link.hasAttribute('download')
        && (!link.target || link.target === '_self')
        && ['http:', 'https:'].includes(link.protocol));
}";

impl Session<'_> {
    pub(super) async fn open(
        &mut self,
        guest: &dyn GuestAgent,
        url: &str,
    ) -> Result<Snapshot, Refusal> {
        self.check(guest, "GET".into(), url.to_owned(), None)
            .await?;
        self.refs.clear();
        let result = self.on_page(guest, page::NavigateParams::new(url)).await?;
        self.settled(guest).await?;
        if result.error_text.is_some() || result.is_download == Some(true) {
            return Err(unavailable("The browser could not load the page."));
        }
        self.snapshot(guest, None).await
    }

    pub(super) async fn act(
        &mut self,
        guest: &dyn GuestAgent,
        action: Action,
    ) -> Result<Snapshot, Refusal> {
        match action {
            Action::Read { find } => return self.snapshot(guest, find.as_deref()).await,
            Action::Click { target } => self.click(guest, &target).await?,
            Action::Type {
                target,
                text,
                submit,
            } => self.r#type(guest, &target, text, submit).await?,
            Action::Back => self.back(guest).await?,
            Action::Scroll { direction } => {
                let expression = match direction {
                    Direction::Up => "window.scrollBy(0, -window.innerHeight)",
                    Direction::Down => "window.scrollBy(0, window.innerHeight)",
                };
                self.on_page(guest, runtime::EvaluateParams::new(expression))
                    .await?;
            }
        }
        self.snapshot(guest, None).await
    }

    pub(super) async fn screenshot(&mut self, guest: &dyn GuestAgent) -> Result<Bytes, Refusal> {
        self.settled(guest).await?;
        let image = self
            .on_page(guest, page::CaptureScreenshotParams::default())
            .await?;
        STANDARD
            .decode::<&str>(image.data.as_ref())
            .map(Bytes::from)
            .map_err(|error| {
                tracing::debug!(%error, "could not decode the browser screenshot");
                unavailable("The browser did not return a screenshot.")
            })
    }

    async fn node(
        &mut self,
        guest: &dyn GuestAgent,
        reference: &str,
    ) -> Result<dom::BackendNodeId, Refusal> {
        // Consume navigation events already queued before looking up a ref.
        self.on_page(guest, page::GetFrameTreeParams::default())
            .await?;
        self.refs
            .get(reference)
            .copied()
            .ok_or_else(|| stale(reference))
    }

    async fn click(&mut self, guest: &dyn GuestAgent, reference: &str) -> Result<(), Refusal> {
        let node = self.node(guest, reference).await?;
        let resolve = dom::ResolveNodeParams {
            backend_node_id: Some(node),
            node_id: None,
            object_group: None,
            execution_context_id: None,
        };
        let element = self.on_page(guest, resolve).await?;
        let object_id = element.object.object_id.ok_or_else(|| stale(reference))?;
        if !self.refs.contains_key(reference) {
            return Err(stale(reference));
        }
        let document = self.document;
        let mut click = runtime::CallFunctionOnParams::new(CLICK);
        click.object_id = Some(object_id);
        click.return_by_value = Some(true);
        let sent = self.on_page(guest, click).await?;
        let navigates = sent
            .result
            .value
            .as_ref()
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| stale(reference))?;
        if navigates {
            self.wait_navigation(guest, document).await?;
        }
        Ok(())
    }

    async fn wait_navigation(
        &mut self,
        guest: &dyn GuestAgent,
        previous: u64,
    ) -> Result<(), Refusal> {
        let commit = async {
            while self.document == previous {
                self.pump(guest).await?;
                if let Some(refused) = self.document_refusal.take() {
                    return Err(refused);
                }
            }
            self.settled(guest).await
        };
        tokio::time::timeout(CALL_DEADLINE, commit)
            .await
            .map_err(|_elapsed| Refusal::new(code::TIMED_OUT, "The page did not finish opening."))?
    }

    async fn r#type(
        &mut self,
        guest: &dyn GuestAgent,
        reference: &str,
        text: String,
        submit: bool,
    ) -> Result<(), Refusal> {
        let node = self.node(guest, reference).await?;
        let focus = dom::FocusParams {
            backend_node_id: Some(node),
            node_id: None,
            object_id: None,
        };
        self.on_page(guest, focus).await?;
        if !self.refs.contains_key(reference) {
            return Err(stale(reference));
        }
        self.on_page(guest, input::InsertTextParams::new(text))
            .await?;
        if submit {
            use input::DispatchKeyEventType::{KeyDown, KeyUp};
            for event in [KeyDown, KeyUp] {
                let mut key = input::DispatchKeyEventParams::new(event);
                key.key = Some("Enter".into());
                key.code = Some("Enter".into());
                key.windows_virtual_key_code = Some(13);
                self.on_page(guest, key).await?;
            }
        }
        Ok(())
    }

    async fn back(&mut self, guest: &dyn GuestAgent) -> Result<(), Refusal> {
        let history = self
            .on_page(guest, page::GetNavigationHistoryParams::default())
            .await?;
        let previous = usize::try_from(history.current_index.saturating_sub(1)).ok();
        let entry = previous
            .and_then(|index| history.entries.get(index))
            .ok_or_else(|| unavailable("The browser has no previous page."))?;
        self.refs.clear();
        let document = self.document;
        self.on_page(guest, page::NavigateToHistoryEntryParams::new(entry.id))
            .await?;
        self.wait_navigation(guest, document).await
    }
}
