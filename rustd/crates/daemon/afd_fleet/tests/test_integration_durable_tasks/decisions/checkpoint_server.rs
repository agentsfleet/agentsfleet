//! A private S3-compatible HTTPS fixture, reached through production SDK requests.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt as _,
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};
use tokio_rustls::TlsAcceptor;

mod delete;
mod protocol;

pub(crate) const HOST: &str = "00000000000000000000000000000000.r2.cloudflarestorage.com";
/// Tigris's global S3 endpoint, which the storage allowlist admits beside R2.
pub(crate) const TIGRIS_HOST: &str = "t3.storage.dev";

/// What a fixture bucket honours of what a request binds.
#[derive(Clone, Copy)]
struct Honours {
    create_only: bool,
    checksum: bool,
}

/// How the fixture decides whether to answer a PUT with `503`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PutRefusal {
    None,
    Ordinal(usize),
    All,
}

pub(crate) struct Server {
    pub client: reqwest::Client,
    address: SocketAddr,
    pub objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    /// Every request served, as its method and path, in order.
    pub requests: Arc<Mutex<Vec<(String, String)>>>,
    /// Which PUTs are refused with `503`.
    refused: Arc<Mutex<PutRefusal>>,
    /// Keys a `DeleteObjects` reply lists under `<Errors>` instead of deleting.
    undeletable: Arc<Mutex<BTreeSet<String>>>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub(crate) async fn start() -> Self {
        Self::start_at(HOST).await
    }

    /// A bucket served under `host`, honouring every bound.
    pub(crate) async fn start_at(host: &'static str) -> Self {
        Self::serving(
            host,
            Honours {
                create_only: true,
                checksum: true,
            },
        )
        .await
    }

    /// A backend that silently replaces an object a create-only write names.
    pub(crate) async fn replacing() -> Self {
        Self::serving(
            HOST,
            Honours {
                create_only: false,
                checksum: true,
            },
        )
        .await
    }

    /// A backend that refuses a second create but stores a body unlike the
    /// checksum its request binds.
    pub(crate) async fn ignoring_checksum() -> Self {
        Self::ignoring_checksum_at(HOST).await
    }

    /// [`Self::ignoring_checksum`], served under `host`.
    pub(crate) async fn ignoring_checksum_at(host: &'static str) -> Self {
        Self::serving(
            host,
            Honours {
                create_only: true,
                checksum: false,
            },
        )
        .await
    }

    /// Lists `key`, a bucket-relative object key, under `<Errors>` in every
    /// `DeleteObjects` reply that names it, and keeps the object.
    pub(crate) fn refuse_delete(&self, key: String) {
        self.undeletable
            .lock()
            .expect("undeletable keys")
            .insert(key);
    }

    /// Answers the `ordinal`th PUT from now, counted from one, with `503` and
    /// stores nothing of it: a bucket that fails one upload of a save.
    pub(crate) fn refuse_put(&self, ordinal: usize) {
        *self.refused.lock().expect("refusal countdown") = PutRefusal::Ordinal(ordinal);
    }

    /// Answers every subsequent PUT with `503`, so object-store retries also
    /// exhaust cleanly when testing a persistent bucket outage.
    pub(crate) fn refuse_all_puts(&self) {
        *self.refused.lock().expect("refusal policy") = PutRefusal::All;
    }

    /// How many requests of `method` named an object under `prefix`.
    pub(crate) fn count(&self, method: &str, prefix: &str) -> usize {
        self.requests
            .lock()
            .expect("request log")
            .iter()
            .filter(|(seen, path)| seen == method && path.starts_with(prefix))
            .count()
    }

    async fn serving(host: &'static str, honours: Honours) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("private object listener");
        let address = socket.local_addr().expect("listener address");
        let (root, tls) = afd_fleet::test_util::tls::server(host);
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins a generated CA hostname to its own ephemeral listener"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(5))
            .add_root_certificate(root)
            .resolve(host, address)
            .build()
            .expect("pinned HTTPS client");
        let objects = Arc::new(Mutex::new(BTreeMap::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let refused = Arc::new(Mutex::new(PutRefusal::None));
        let undeletable = Arc::new(Mutex::new(BTreeSet::new()));
        let state = State {
            objects: Arc::clone(&objects),
            requests: Arc::clone(&requests),
            refused: Arc::clone(&refused),
            undeletable: Arc::clone(&undeletable),
            honours,
        };
        let (stop, stopped) = oneshot::channel();
        let worker = tokio::spawn(serve(socket, tls, state, stopped));
        Self {
            client,
            address,
            objects,
            requests,
            refused,
            undeletable,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    pub(crate) async fn finish(mut self) {
        self.stop
            .take()
            .expect("stop handle")
            .send(())
            .expect("worker alive");
        tokio::time::timeout(Duration::from_secs(5), self.worker.take().expect("worker"))
            .await
            .expect("bounded server shutdown")
            .expect("server assertions");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

/// What the serving task owns: the bucket, its request log and what it honours.
struct State {
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    requests: Arc<Mutex<Vec<(String, String)>>>,
    refused: Arc<Mutex<PutRefusal>>,
    undeletable: Arc<Mutex<BTreeSet<String>>>,
    honours: Honours,
}

async fn serve(
    socket: TcpListener,
    tls: TlsAcceptor,
    state: State,
    mut stopped: oneshot::Receiver<()>,
) {
    loop {
        let accepted = tokio::select! {
            _ = &mut stopped => break,
            accepted = socket.accept() => accepted,
        };
        let (socket, _) = accepted.expect("SDK connects");
        // A client may hang up once it has its answer, or before: that ends its
        // own connection, and the next client is still served.
        let _hung_up = answer(socket, &tls, &state).await;
    }
}

/// Answers the one request `socket` carries.
///
/// # Errors
/// The client left before its connection closed.
async fn answer(socket: TcpStream, tls: &TlsAcceptor, state: &State) -> io::Result<()> {
    let mut stream = tls.accept(socket).await?;
    let request = protocol::read(&mut stream).await?;
    state
        .requests
        .lock()
        .expect("request log")
        .push((request.method.clone(), request.path.clone()));
    let (status, body) = if request.method == "PUT" && refused(&state.refused) {
        (503, vec![])
    } else {
        respond(request, state)
    };
    let header = format!(
        "HTTP/1.1 {status} Result\r\nContent-Length: {}\r\nETag: \"fixture-etag\"\r\nLast-Modified: Wed, 04 Nov 2026 00:00:00 GMT\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

/// Whether this PUT is refused under the test's refusal policy.
fn refused(policy: &Mutex<PutRefusal>) -> bool {
    let mut state = policy.lock().expect("refusal policy");
    match *state {
        PutRefusal::None => false,
        PutRefusal::All => true,
        PutRefusal::Ordinal(left) => {
            let now = left == 1;
            *state = left
                .checked_sub(1)
                .filter(|next| *next > 0)
                .map_or(PutRefusal::None, PutRefusal::Ordinal);
            now
        }
    }
}

fn respond(request: protocol::Request, state: &State) -> (u16, Vec<u8>) {
    let honours = state.honours;
    let mut objects = state.objects.lock().expect("object state");
    let response = match request.method.as_str() {
        "PUT"
            if honours.create_only
                && request.create_only
                && objects.contains_key(&request.path) =>
        {
            Some((412, vec![]))
        }
        "PUT" if honours.checksum && !checksum_matches(&request) => {
            Some((400, b"BadDigest".to_vec()))
        }
        "PUT" => {
            objects.insert(request.path, request.body);
            Some((200, vec![]))
        }
        "GET" => Some(
            objects
                .get(&request.path)
                .map_or((404, vec![]), |body| (200, body.clone())),
        ),
        "DELETE" => {
            objects.remove(&request.path);
            Some((204, vec![]))
        }
        "POST" => {
            let undeletable = state.undeletable.lock().expect("undeletable keys");
            Some((200, delete::objects(&request, &mut objects, &undeletable)))
        }
        _ => None,
    };
    response.expect("unexpected SDK method")
}

/// Whether a PUT's body is the one its bound checksum names; a PUT binding
/// none binds nothing.
fn checksum_matches(request: &protocol::Request) -> bool {
    request.checksum.as_ref().is_none_or(|bound| {
        let digest = hex::decode(af_core::etag::sha256_hex(&request.body)).expect("hex digest");
        *bound == base64::Engine::encode(&base64::prelude::BASE64_STANDARD, digest)
    })
}

/// A client that hangs up costs only its own connection.
#[tokio::test]
async fn a_client_that_hangs_up_leaves_the_next_one_served() {
    let server = Server::start().await;
    drop(
        TcpStream::connect(server.address)
            .await
            .expect("a connection"),
    );
    let next = server
        .client
        .get(format!("https://{HOST}/bucket/absent"))
        .send()
        .await
        .expect("the next client is served");
    assert_eq!(next.status(), reqwest::StatusCode::NOT_FOUND);
    server.finish().await;
}
