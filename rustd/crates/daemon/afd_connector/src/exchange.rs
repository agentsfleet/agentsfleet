//! Redeeming an authorization code at the provider that issued it.
//!
//! # The one call in this crate that leaves the process
//!
//! It is deliberately the whole of what this module does. Composing the form is
//! [`crate::oauth`]'s, reading the answer is [`crate::grant`]'s, and what is
//! left here is the send and the classification of what came back. That split
//! is what lets the other two be proven with no network in reach.
//!
//! # Nothing here logs a body
//!
//! The request carries this deployment's client secret and the answer carries a
//! tenant's freshly minted token. Neither is logged, at any level, and the
//! error this module raises carries a STATUS rather than a body for the same
//! reason (RULE VLT). What an operator gets is which provider, and what it
//! answered.

use af_crypto::secret::{SecretBytes, SecretString};
use reqwest::header::ACCEPT;

use crate::error::{self, Result};
use crate::provider::Provider;
use crate::registry::catalogue::ClientAuth;

/// What every provider is asked to answer the exchange in.
///
/// Not decoration, and not a default a client library supplies: GitHub's token
/// endpoint answers `application/x-www-form-urlencoded` unless a caller asks
/// for JSON, while [`crate::complete`] reads every provider's answer with
/// `serde_json`. Without this header the code IS redeemed and the grant IS
/// issued, and the daemon then cannot read what came back — `UZ-CONN-006` over
/// a connection the provider considers made. A live GitHub connect without the
/// header is what proved it is needed.
const ACCEPT_JSON: &str = "application/json";

/// What a provider answered the exchange with.
///
/// The raw body, because the shape is the PROVIDER's — Slack's
/// `{"ok":true,"access_token":…}` is not Linear's — and reading it is
/// [`crate::grant`]'s, beside the parse that knows which provider it holds.
#[derive(Clone)]
pub struct Exchanged {
    /// The body, unread. Never logged — see the module note.
    body: SecretString,
}

impl Exchanged {
    /// The body, for the provider parse that knows its shape.
    #[must_use]
    pub fn body(&self) -> &str {
        self.body.expose()
    }
}

/// Renders as its provenance rather than its content.
///
/// Derived `Debug` would put a bearer token in whatever printed it — a
/// `dbg!`, a panic message, a `?err` field on a trace line — so the derive is
/// deliberately not taken.
impl std::fmt::Debug for Exchanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Exchanged(<redacted provider grant>)")
    }
}

/// The platform app credentials one connector's exchange is signed with.
///
/// Read from the deployment's admin workspace — one OAuth app per connector
/// serving every tenant. The secret half is [`SecretBytes`], which zeroes when
/// it drops, so it is never a `String` on the way through.
#[derive(Debug)]
pub struct AppCredentials {
    /// The public half, which rides the authorize URL.
    pub client_id: String,
    /// The half that proves this deployment owns the app.
    pub client_secret: SecretBytes,
}

/// The client an exchange goes out on.
///
/// A struct rather than a free function taking a client, because the endpoint
/// override belongs beside it: an integration lane points every exchange at a
/// loopback provider, and threading that through each call site is how one call
/// site ends up dialling the real vendor from a test.
#[derive(Debug, Clone)]
pub struct Exchange {
    /// The client every call here goes out on. Cheap to clone — a handle over
    /// a shared connection pool.
    client: reqwest::Client,
    /// Where every exchange goes instead, when a lane pointed them somewhere.
    ///
    /// Always wins when set, including over Zoho's per-callback data centre:
    /// a lane that has pinned an endpoint must not have a `location` parameter
    /// send one provider's exchange to the real vendor.
    endpoint_override: Option<String>,
}

impl Exchange {
    /// Binds the exchange to a client, dialling providers as they publish.
    #[must_use]
    pub const fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            endpoint_override: None,
        }
    }

    /// Where a lane pointed this exchange, if it pointed it anywhere.
    ///
    /// Narrow on purpose, where a `client()` accessor would not be (see
    /// [`Self::client`]): what a provider's SECOND call needs is not this
    /// exchange's client but the host a lane pinned, so every host one connect
    /// dials moves together. [`crate::endpoint::redirected`] is what composes
    /// on it, and the module note there is why one knob rather than two.
    pub(crate) fn pinned_endpoint(&self) -> Option<&str> {
        self.endpoint_override.as_deref()
    }

    /// The same exchange, with every call pointed at one endpoint.
    #[must_use]
    pub fn pointed_at(self, endpoint: String) -> Self {
        Self {
            endpoint_override: Some(endpoint),
            ..self
        }
    }

    /// The request every redemption goes out as, headers and all.
    ///
    /// Extracted and named because the HEADERS are a contract with the vendor,
    /// and a contract nothing exercises is a comment. `redeem` cannot be
    /// reached from a live test without a valid authorization code, and a test
    /// that rebuilt this request would assert its own spelling rather than the
    /// daemon's — which is how the missing `Accept` survived 409 green tests.
    /// `tests/integration_vendor_contract.rs` sends THIS builder at the real endpoints.
    fn request(client: &reqwest::Client, endpoint: &str) -> reqwest::RequestBuilder {
        client.post(endpoint).header(ACCEPT, ACCEPT_JSON)
    }

    /// The exchange request, for the suite that proves the vendor contract.
    ///
    /// Feature-gated rather than plain `pub`: production has no use for a
    /// request it does not send, and the seam exists so a live test can send
    /// the daemon's OWN request instead of a lookalike.
    #[cfg(feature = "test-util")]
    pub fn probe_request(
        &self,
        endpoint: &str,
        form: &[(&'static str, &str)],
    ) -> reqwest::RequestBuilder {
        Self::request(&self.client, endpoint).form(form)
    }

    /// Redeems `code` at `endpoint` for whatever grant the provider issues.
    ///
    /// # Errors
    /// Reports a provider that could not be reached and one that answered and
    /// refused — see [`crate::error`] on why those are two failures rather than
    /// one. A body this build cannot read is [`crate::grant`]'s to report.
    pub async fn redeem(
        &self,
        provider: Provider,
        endpoint: &str,
        credentials: &AppCredentials,
        code: &str,
        redirect_uri: &str,
        nonce: &str,
    ) -> Result<Exchanged> {
        let verifier = provider
            .hosted()
            .map(|_| crate::mcp::hosted::verifier(credentials, nonce));
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
        ];
        if let Some(verifier) = &verifier {
            form.push(("code_verifier", verifier.expose()));
        }
        let endpoint = self.endpoint_override.as_deref().unwrap_or(endpoint);
        let answer = token_request(&self.client, endpoint, provider, credentials, form)?
            .send()
            .await
            .inspect_err(|_source| {
                // The provider and nothing else: the form held the client
                // secret, and `reqwest`'s own error renders the URL it dialled.
                let (provider, event) = (provider.id(), &"connector_exchange_unreachable");
                tracing::warn!(provider, event);
            })?;

        let status = answer.status();
        if !status.is_success() {
            let refused = status.as_u16();
            let (provider, status, event) = (provider.id(), refused, &"connector_exchange_refused");
            tracing::warn!(provider, status, event);
            return Err(error::exchange_refused(refused));
        }

        // Read as text rather than through `Response::json`: this workspace
        // resolves `reqwest` without its `json` feature, and turning one on for
        // one call site would put `serde_json` inside every other crate's HTTP
        // Read as text so malformed responses keep their bounded body shape.
        Ok(Exchanged {
            body: SecretString::new(answer.text().await?),
        })
    }
}

/// Apply the same registered client authentication to code and refresh exchanges.
pub(crate) fn token_request<'a>(
    client: &reqwest::Client,
    endpoint: &str,
    provider: Provider,
    credentials: &'a AppCredentials,
    mut form: Vec<(&'static str, &'a str)>,
) -> Result<reqwest::RequestBuilder> {
    let auth = provider
        .hosted()
        .map_or(ClientAuth::ClientSecretPost, |p| p.client_auth);
    let mut request = Exchange::request(client, endpoint);
    if let Some(profile) = provider.hosted().filter(|p| p.send_resource) {
        form.push(("resource", &profile.resource));
    }
    let id = credentials.client_id.as_str();
    let secret = std::str::from_utf8(credentials.client_secret.expose())
        .map_err(|_invalid_utf8| error::exchange_unreadable())?;
    match auth {
        ClientAuth::ClientSecretPost => form.extend([("client_id", id), ("client_secret", secret)]),
        ClientAuth::None => form.push(("client_id", id)),
        ClientAuth::ClientSecretBasic => {
            let encode = |value: &str| {
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
            };
            request = request.basic_auth(encode(id), Some(encode(secret)));
        }
    }
    Ok(request.form(&form))
}

#[cfg(test)]
mod tests {
    use super::Exchanged;
    use af_crypto::secret::SecretString;

    /// The body never renders, however it is printed.
    ///
    /// A derived `Debug` would put a tenant's freshly minted bearer token into
    /// a panic message or a `?err` trace field, which is exactly the class of
    /// leak RULE VLT exists for.
    #[test]
    fn a_provider_grant_does_not_render_its_body() {
        let exchanged = Exchanged {
            body: SecretString::new(String::from(r#"{"access_token":"xoxb-not-a-real-token"}"#)),
        };

        let rendered = format!("{exchanged:?}");

        assert!(!rendered.contains("xoxb"));
        assert_eq!(rendered, "Exchanged(<redacted provider grant>)");
    }

    #[tokio::test]
    async fn redeem_reports_unreachable_and_non_success_statuses()
    -> Result<(), Box<dyn std::error::Error>> {
        let creds = super::AppCredentials {
            client_id: "cid".to_owned(),
            client_secret: af_crypto::secret::SecretBytes::new(b"csec".to_vec()),
        };

        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let closed_addr = closed.local_addr()?;
        drop(closed);
        let client = afd_identity::direct(std::time::Duration::from_secs(5)).build()?;
        let exchange = super::Exchange::new(client);
        let unreachable = exchange
            .redeem(
                crate::Provider::Linear,
                &format!("http://{closed_addr}/token"),
                &creds,
                "code-1",
                "https://app.example.test/cb",
                "nonce-1",
            )
            .await;
        assert!(unreachable.err().is_some());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let app =
            axum::Router::new().fallback(async || (axum::http::StatusCode::BAD_REQUEST, "bad"));
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let _served = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _stopped = stop_rx.await;
                })
                .await;
        });
        let refused = exchange
            .redeem(
                crate::Provider::Linear,
                &format!("http://{addr}/token"),
                &creds,
                "code-1",
                "https://app.example.test/cb",
                "nonce-1",
            )
            .await;
        let _sent = stop_tx.send(());
        let _joined = server.await;
        assert!(refused.err().is_some());
        Ok(())
    }
}
