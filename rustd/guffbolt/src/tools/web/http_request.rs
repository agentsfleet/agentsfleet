//! `http_request`: one HTTPS request under the network policy and the
//! outbound hook's origin rules.
//!
//! The arguments are `url`, `method`, `headers`, `body` and `secret`, and the answer is
//! `Status: N` then the body. Every policy rule is the run's outbound hook's,
//! so this handler only drafts the request and words the answer.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

use super::answered;
use crate::tool::ToolOutput;
use crate::tools::outbound::{
    Outbound, RESPONSE_MAX_BYTES, Redirects, Request as Draft, Response, SignInChoice,
};
use crate::tools::{Context, Handler, Schema};

/// The method a request that names none is sent with.
const DEFAULT_METHOD: &str = "GET";
const INCOMPLETE_BODY: &str = "[Incomplete response body omitted; the source was truncated]";
/// The longest body handed over. It goes to the model whole, so the model's
/// context window bounds it, not what the hook can read.
const SHOWN_MAX_BYTES: usize = 1024 * 1024;
const LONG_BODY: &str = "[Response body omitted; it is too long to read whole. Ask for less of it, or read the page with web_fetch]";

/// `http_request`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// An https URL on an allowed host.
    url: String,
    /// `GET` (the default), `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE` or
    /// `OPTIONS`.
    method: Option<String>,
    /// Request headers. Do not write credentials here for signed-in hosts: the
    /// guard attaches them automatically.
    headers: Option<BTreeMap<String, String>>,
    /// The body, sent as written.
    body: Option<String>,
    /// The name of the sign-in to send, for a host that has more than one.
    secret: Option<String>,
}

backed! {
    /// Sends one request through the run's outbound hook.
    HttpRequest over Outbound
}

impl Handler for HttpRequest<'_> {
    const NAME: &'static str = "http_request";
    const DESCRIPTION: &'static str = "Send one HTTPS request to an allowed host and return its status and up to 1 MiB of a \
        complete body. Use web_fetch when you need readable page text. Truncated bodies are \
        omitted with an incomplete-source notice. Requests to signed-in hosts are authenticated \
        automatically; do not write credentials in headers or URLs. When a host has several \
        sign-ins, name one in `secret`. Supplied headers are removed \
        permanently after an origin change. Temporary URLs stay private.";
    const EXAMPLES: &'static [&'static str] =
        &[r#"{"url":"https://api.example.com/v1/status","method":"GET"}"#];
    type Arguments = Request;

    fn schema(&self) -> Schema {
        let most = self.backend.max_redirects();
        let description = format!(
            "{} A GET without a body follows up to {most} redirects, admitting every \
             target under the same policy.",
            Self::DESCRIPTION
        );
        Schema::of::<Request>(Self::DESCRIPTION).with_description(description)
    }

    async fn run(&self, arguments: Request, _context: Context<'_>) -> ToolOutput {
        let method = arguments
            .method
            .unwrap_or_else(|| DEFAULT_METHOD.to_owned());
        // A bodyless GET follows its redirects, each target admitted again.
        let redirects = if method.eq_ignore_ascii_case(DEFAULT_METHOD) && arguments.body.is_none() {
            Redirects::Follow
        } else {
            Redirects::Stop
        };
        let draft = Draft {
            method,
            url: arguments.url,
            headers: arguments.headers.unwrap_or_default().into_iter().collect(),
            body: arguments.body,
            sign_in: arguments
                .secret
                .map_or(SignInChoice::Automatic, SignInChoice::Named),
            redirects,
        };
        match self.backend.send(Self::NAME, draft).await {
            Ok(inbound) => answered(inbound.status, render(&inbound)),
            Err(refused) => refused.into(),
        }
    }
}

/// What the model reads back: the status, where a redirect points, and the
/// body. A truncated body is unusable as a complete source; do not spend the
/// model's context on its potentially megabyte-sized prefix.
fn render(inbound: &Response) -> String {
    let location = inbound
        .location
        .as_deref()
        .map_or_default(|origin| format!("Location: {origin}\n"));
    let cut = if inbound.truncated {
        format!("[Response truncated at {RESPONSE_MAX_BYTES} bytes]\n")
    } else {
        String::new()
    };
    let content_type = inbound
        .content_type
        .as_ref()
        .map_or_default(|value| format!("Content-Type: {value}\n"));
    let lossy = if inbound.lossy {
        "[Response contains replaced non-UTF-8 bytes]\n"
    } else {
        ""
    };
    let hops = if inbound.followed_redirects > 0 {
        format!("Redirects followed: {}\n", inbound.followed_redirects)
    } else {
        String::new()
    };
    let body = if inbound.truncated && !inbound.body.is_empty() {
        INCOMPLETE_BODY
    } else if inbound.body.len() > SHOWN_MAX_BYTES {
        LONG_BODY
    } else {
        &inbound.body
    };
    format!(
        "Status: {}\n{location}{content_type}{hops}{cut}{lossy}\nResponse Body:\n{body}",
        inbound.status
    )
}

#[cfg(test)]
#[path = "http_request_body_tests.rs"]
mod body_tests;
