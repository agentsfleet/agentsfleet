//! The runner verbs over HTTP, against a real `agentsfleetd`.

use std::time::Duration;

use af_wire::durable_task::PUBLICATION_TIME;
use reqwest::StatusCode;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use url::Url;
use zeroize::Zeroizing;

use super::{Call, Reply, RunnerApi};
use crate::config::Config;
use crate::error::{self, Result};

/// The media type every runner request body is.
const APPLICATION_JSON: HeaderValue = HeaderValue::from_static("application/json");
/// What precedes the token in `Authorization`.
const BEARER: &str = "Bearer ";
/// How long one call may take, end to end, before it counts as a transport
/// failure, unless the runner's file chooses another. It must outlast the
/// daemon's message deadline (asserted below, and checked against a chosen
/// one at boot); renewal races its own deadline rather than relying on this.
// limit: RN14
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(20);

// The daemon bounds a message post by its own deadline and answers
// `delivered: false` past it; a call timeout shorter than that would read a
// slow channel as a daemon that never answered, and the model would post the
// line again.
const _: () = assert!(
    af_wire::message_verb::MESSAGE_DELIVERY_DEADLINE.as_secs() < CALL_TIMEOUT.as_secs(),
    "the runner's call timeout must outlast the daemon's message deadline"
);
/// Why a token was refused before any call.
const DETAIL_TOKEN_UNPRINTABLE: &str =
    "AGENTSFLEET_RUNNER_TOKEN holds a byte a header cannot carry";

/// The daemon at `AGENTSFLEET_API_URL`, authenticated by the runner's token.
#[derive(Debug)]
pub(crate) struct HttpRunnerApi {
    client: reqwest::Client,
    base: Url,
    /// How long a publication may take: the daemon rebuilds the change on
    /// GitHub, then writes it there, and only then answers.
    publication: Duration,
}

impl HttpRunnerApi {
    /// Builds a client for the configured daemon, its token set once on
    /// every request it sends.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let bearer = Zeroizing::new(format!("{BEARER}{}", config.token().expose()));
        let mut authorization = HeaderValue::from_str(&bearer)
            .map_err(|_unprintable| error::config(DETAIL_TOKEN_UNPRINTABLE))?;
        authorization.set_sensitive(true);
        #[expect(
            clippy::disallowed_methods,
            reason = "the runner's client to its own daemon; afd_identity::direct is a daemon crate the runner does not depend on, and its no_proxy would change how this client routes on a host with an environment proxy"
        )]
        let client = reqwest::Client::builder()
            .timeout(config.tuning().call_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, authorization)]))
            .build()
            .map_err(error::client)?;
        Ok(Self {
            client,
            base: config.api_url().clone(),
            publication: config.tuning().call_timeout + PUBLICATION_TIME * 2,
        })
    }
}

#[async_trait::async_trait]
impl RunnerApi for HttpRunnerApi {
    async fn send(&self, call: Call) -> Result<Reply> {
        if matches!(
            call.verb,
            super::Verb::Heartbeat
                | super::Verb::Renew
                | super::Verb::Progress
                | super::Verb::Report
                | super::Verb::Folds
        ) {
            return Err(error::ErrorKind::StreamProtocol.into());
        }
        // Relative, so a base carrying a path prefix keeps it.
        let url = self.base.join(call.path.trim_start_matches('/'))?;
        let request = self.client.request(call.verb.method().http(), url);
        let request = match call.body {
            Some(body) if call.verb == super::Verb::Artifacts => request
                .header(CONTENT_TYPE, "application/octet-stream")
                .body(body),
            Some(body) => request.header(CONTENT_TYPE, APPLICATION_JSON).body(body),
            None => request,
        };
        let request = if call.verb == super::Verb::DurableTaskEffectPublish {
            request.timeout(self.publication)
        } else {
            request
        };
        let response = request.send().await.map_err(error::transport(call.verb))?;
        let status = response.status();
        let retry_after = af_providers::retry_after(response.headers());
        let body = response
            .bytes()
            .await
            .map_err(error::transport(call.verb))?;
        match status {
            ok if ok.is_success() => Ok(Reply {
                created: ok == StatusCode::CREATED,
                bytes: body,
            }),
            busy if busy.is_server_error()
                || matches!(
                    busy,
                    StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT
                ) =>
            {
                Err(error::unavailable_with_retry_after(
                    call.verb,
                    busy.as_u16(),
                    &body,
                    retry_after,
                ))
            }
            refused => Err(error::refused_with_body(call.verb, refused.as_u16(), &body)),
        }
    }
}
