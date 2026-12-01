//! The run's browser backend, lent to all loops of its turn.

use bytes::Bytes;
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use guffbolt::tools::{Refusal, code};

pub(crate) const EVENT_REFUSED: &str = "tool_refused";

#[derive(Debug)]
pub(crate) struct RunBrowser<'run> {
    source: Option<&'run dyn Browser>,
    run_id: &'run str,
}

impl<'run> RunBrowser<'run> {
    pub(crate) const fn new(source: Option<&'run dyn Browser>, run_id: &'run str) -> Self {
        Self { source, run_id }
    }

    fn source(&self, tool: &str) -> Result<&dyn Browser, Refusal> {
        self.source.ok_or_else(|| {
            let run_id = self.run_id;
            let error_code = code::BROWSER_UNAVAILABLE.as_str();
            let event = EVENT_REFUSED;
            tracing::info!(run_id, tool, error_code, event);
            Refusal::new(
                code::BROWSER_UNAVAILABLE,
                "This sandbox engine supplies no browser.",
            )
        })
    }
}

impl Browser for RunBrowser<'_> {
    fn open<'a>(&'a self, url: &'a str) -> BrowserFuture<'a, Snapshot> {
        Box::pin(async move {
            self.source(crate::catalog::BROWSER_OPEN.name())?
                .open(url)
                .await
        })
    }

    fn act(&self, action: Action) -> BrowserFuture<'_, Snapshot> {
        Box::pin(async move {
            self.source(crate::catalog::BROWSER.name())?
                .act(action)
                .await
        })
    }

    fn screenshot(&self) -> BrowserFuture<'_, Bytes> {
        Box::pin(async move {
            self.source(crate::catalog::SCREENSHOT.name())?
                .screenshot()
                .await
        })
    }
}
