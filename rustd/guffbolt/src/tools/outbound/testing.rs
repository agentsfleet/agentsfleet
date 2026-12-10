//! Stand-ins for the network a guard test reaches: a lookup with fixed
//! answers that records every name it is asked, and a listener that counts
//! the connections made to it.

#![expect(
    clippy::expect_used,
    reason = "test fixture: a failed precondition should fail the test loudly"
)]

use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::{Stream, StreamExt as _, stream};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::net::{TcpListener, TcpStream};

/// A lookup that answers each name it holds with fixed addresses, refuses
/// any other, and records every name it was asked, in order.
#[derive(Debug, Default)]
pub(crate) struct FixedLookup {
    answers: BTreeMap<String, Vec<SocketAddr>>,
    asked: Mutex<Vec<String>>,
}

impl FixedLookup {
    /// The same, answering `name` with `addresses`.
    pub(crate) fn answering(mut self, name: &str, addresses: &[SocketAddr]) -> Self {
        self.answers.insert(name.to_owned(), addresses.to_vec());
        self
    }

    /// Every name it was asked, in order.
    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Resolve for FixedLookup {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(host.clone());
        let answer: Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> =
            self.answers.get(&host).cloned().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no answer for {host}")).into()
            });
        Box::pin(std::future::ready(
            answer.map(|addresses| Box::new(addresses.into_iter()) as Addrs),
        ))
    }
}

/// A listener on loopback that accepts each connection, counts it and drops
/// it. The count rises before the drop, so a client the drop fails has been
/// counted by the time it sees the failure.
#[derive(Debug)]
pub(crate) struct Counted {
    /// Where it listens.
    pub(crate) address: SocketAddr,
    connections: Arc<AtomicUsize>,
}

impl Counted {
    pub(crate) async fn listen() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback takes a listener");
        let address = listener
            .local_addr()
            .expect("a bound listener has an address");
        let connections = Arc::new(AtomicUsize::new(0));
        tokio::spawn(count_connections(
            incoming(listener),
            Arc::clone(&connections),
        ));
        Self {
            address,
            connections,
        }
    }

    /// How many connections reached it.
    pub(crate) fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

pub(super) fn incoming(listener: TcpListener) -> impl Stream<Item = TcpStream> + Send {
    stream::unfold(listener, async |listener| {
        listener
            .accept()
            .await
            .ok()
            .map(|(socket, _peer)| (socket, listener))
    })
}

async fn count_connections(incoming: impl Stream<Item = TcpStream>, counted: Arc<AtomicUsize>) {
    let mut incoming = std::pin::pin!(incoming);
    while let Some(socket) = incoming.next().await {
        counted.fetch_add(1, Ordering::SeqCst);
        drop(socket);
    }
}

#[tokio::test]
async fn the_connection_counter_exits_when_its_input_stream_closes() {
    use tokio::io::AsyncReadExt as _;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let address = listener.local_addr().expect("bound address");
    let (client, connection) = tokio::join!(TcpStream::connect(address), listener.accept());
    let mut client = client.expect("loopback connection");
    let (socket, _) = connection.expect("accepted connection");
    let counted = Arc::new(AtomicUsize::new(0));

    count_connections(stream::iter([socket]), Arc::clone(&counted)).await;

    assert_eq!(counted.load(Ordering::SeqCst), 1);
    assert_eq!(client.read(&mut [0]).await.expect("socket closes"), 0);
}

#[tokio::test]
async fn the_connection_counter_records_a_socket_before_closing_it() {
    use tokio::io::AsyncReadExt as _;

    let counted = Counted::listen().await;
    let mut stream = TcpStream::connect(counted.address)
        .await
        .expect("connect to the test listener");
    let mut byte = [0];

    let result = stream
        .read(&mut byte)
        .await
        .expect("read from the test listener");

    assert_eq!(result, 0);
    assert_eq!(counted.connections(), 1);
}
