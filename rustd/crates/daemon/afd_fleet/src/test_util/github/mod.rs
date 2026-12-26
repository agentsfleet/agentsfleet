//! Scripted real TLS transport for the fixed GitHub origin; no production URL override.
//!
//! Every request a reply is scripted for is checked against it in order, and a
//! request nothing was scripted for fails the test. The durable-task suites
//! here and `af_e2e`'s booted daemon both publish through it.
#![expect(
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test support: a request the script did not expect is a failed test"
)]

use serde_json::Value;
use std::{
    collections::VecDeque,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

mod exchange;
mod listener;
mod script;
#[cfg(test)]
mod tests;

use listener::{Request, respond};
pub use script::{script_head_check, script_head_moved, script_publish};

/// The fixed origin every GitHub call goes to.
pub const HOST: &str = "api.github.com";

/// The installation token the App exchange below mints, and every scripted
/// request carries unless the server was started [`Server::bearing`] another.
pub const TOKEN: &str = "native-test-read-token";

/// Optional async hook invoked for each incoming HTTP request on the scripted TLS listener.
type RequestHook = Box<dyn Fn(String, String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

/// A scripted `api.github.com` on an ephemeral loopback listener.
pub struct Server {
    /// A client pinned to this server: its CA trusted, its host resolved here.
    pub client: reqwest::Client,
    root: reqwest::Certificate,
    address: std::net::SocketAddr,
    replies: Arc<Mutex<VecDeque<Value>>>,
    /// Every request read, as `METHOD path`, in arrival order.
    received: Arc<Mutex<Vec<String>>>,
    exchange: Arc<Mutex<Option<exchange::Exchange>>>,
    on_request: Arc<Mutex<Option<RequestHook>>>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Serves `replies` in order to requests bearing [`TOKEN`].
    pub async fn start(replies: Vec<Value>) -> Self {
        Self::bearing(TOKEN, replies).await
    }

    /// Serves `replies` in order to requests bearing `token`, the one a
    /// booted daemon's exchanger mints.
    pub async fn bearing(token: &'static str, replies: Vec<Value>) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("private Github listener");
        let address = socket.local_addr().expect("listener address");
        let (root, tls) = super::tls::server(HOST);
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins a generated CA hostname to its own ephemeral listener"
        )]
        let client = pin(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(5)),
            &root,
            address,
        )
        .build()
        .expect("pinned HTTPS client");
        let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
        let owned = Arc::clone(&replies);
        let received = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&received);
        let exchange = Arc::new(Mutex::new(None));
        let app = Arc::clone(&exchange);
        let on_request: Arc<Mutex<Option<RequestHook>>> = Arc::new(Mutex::new(None));
        let hook = Arc::clone(&on_request);
        let (stop, mut stopped) = oneshot::channel();
        let worker = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = &mut stopped => break,
                    accepted = socket.accept() => accepted,
                };
                let (socket, _) = accepted.expect("native reader connects");
                let mut stream = tls.accept(socket).await.expect("verified TLS handshake");
                respond(&mut stream, (&owned, &heard), &app, &hook, token).await;
            }
        });
        Self {
            client,
            root,
            address,
            replies,
            received,
            exchange,
            on_request,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    /// Registers an async hook awaited inside the TLS server as each HTTP request arrives.
    pub fn observe_requests<F, Fut>(&self, hook: F)
    where
        F: Fn(String, String) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        *self.on_request.lock().expect("request hook") =
            Some(Box::new(move |method, path| Box::pin(hook(method, path))));
    }
    /// `builder`, pinned to this server as [`Self::client`] is: for a caller
    /// that brings its own client's bounds, such as a booted daemon's.
    pub fn pin(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        pin(builder, &self.root, self.address)
    }

    /// Answers the App installation read and token mint for `installation`,
    /// verifying each request's JWT against `public_key`.
    pub fn app(&self, installation: u32, public_key: &str, write: bool) {
        let mut exchange = self.exchange.lock().expect("App exchange configuration");
        assert!(exchange.is_none(), "one workspace installation per server");
        *exchange = Some(exchange::Exchange::new(installation, public_key, write));
    }
    /// Takes `permission` away from the App's installation, once
    /// [`Self::app`] made one.
    pub fn withhold(&self, permission: &str) {
        let mut exchange = self.exchange.lock().expect("App exchange configuration");
        exchange
            .as_mut()
            .expect("an installation")
            .withhold(permission);
    }
    /// Gives `permission` to the App's installation, as an owner does on GitHub.
    pub fn grant(&self, permission: &str) {
        let mut exchange = self.exchange.lock().expect("App exchange configuration");
        exchange
            .as_mut()
            .expect("an installation")
            .grant(permission);
    }
    /// Scripts one more reply, after those already queued.
    pub fn push(&self, reply: Value) {
        self.replies.lock().expect("replies").push_back(reply);
    }
    /// How many scripted replies no request has taken yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.replies.lock().expect("replies").len()
    }

    /// What this server saw, for a test that timed out waiting on it: each
    /// request read, the scripted requests still unmet, and whether the
    /// listener stopped, which before [`Self::finish`] means a request failed
    /// its script and took the listener down with its assertion.
    pub fn evidence(&self) -> String {
        let received = self.received.lock().expect("received").clone();
        let unmet: Vec<String> = self
            .replies
            .lock()
            .expect("replies")
            .iter()
            .map(|reply| {
                reply.get("fixture_request").map_or_else(
                    || "POST /graphql (history)".to_owned(),
                    |request| {
                        let field = |name| request.get(name).and_then(Value::as_str).unwrap_or("?");
                        format!("{} {}", field("method"), field("path"))
                    },
                )
            })
            .collect();
        let stopped = self.worker.as_ref().is_none_or(JoinHandle::is_finished);
        format!(
            "GitHub received {received:#?}; still scripted {unmet:#?}; listener stopped: {stopped}"
        )
    }

    /// Stops the listener and proves every scripted reply was requested.
    pub async fn finish(mut self) {
        self.stop
            .take()
            .expect("stop handle")
            .send(())
            .expect("worker alive");
        tokio::time::timeout(Duration::from_secs(5), self.worker.take().expect("worker"))
            .await
            .expect("bounded shutdown")
            .expect("server assertions");
        if let Some(exchange) = &*self.exchange.lock().expect("App exchange") {
            exchange.finish();
        }
        assert!(
            self.replies.lock().expect("replies").is_empty(),
            "all evidence requests reached transport"
        );
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

/// Trusts `root` and resolves [`HOST`] to `address`.
fn pin(
    builder: reqwest::ClientBuilder,
    root: &reqwest::Certificate,
    address: std::net::SocketAddr,
) -> reqwest::ClientBuilder {
    builder
        .add_root_certificate(root.clone())
        .resolve(HOST, address)
}
