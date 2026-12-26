//! The host's bytes reach the loopback port they name, and no other peer's do.
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::collections::VecDeque;
use std::io;
use std::net::Ipv4Addr;

use af_core::test_util::trace::Capture;
use af_guest_wire::{HOST_CID, loopback_request};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
use tokio::net::TcpListener;

use super::{forward, serve};

/// More than one copy's worth, each way.
const ANSWER_BYTES: usize = 300 * 1024;

/// A server on this machine's loopback, and the request that names it.
async fn listening() -> (TcpListener, [u8; 4]) {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    (server, loopback_request(port))
}

/// The connections it was given, in order, each with its peer, then a failure.
fn next(listener: &mut VecDeque<(DuplexStream, u32)>) -> io::Result<(DuplexStream, u32)> {
    listener
        .pop_front()
        .ok_or_else(|| io::ErrorKind::ConnectionAborted.into())
}

// Value: protects=the runner drives a browser that listens only inside the
// sandbox; fails_when=the port is read wrong, a byte after it is lost or
// changed, or one side's end is not passed on; seam=forward over a real
// loopback server; no_claim=vsock, which the Linux lanes prove.
#[tokio::test]
async fn the_hosts_bytes_reach_the_port_it_names_and_the_answer_comes_back() {
    let (server, request) = listening().await;
    let (mut host, guest) = tokio::io::duplex(8 * 1024);
    let passing = tokio::spawn(forward(guest));
    let answering = tokio::spawn(async move {
        let (mut peer, _from) = server.accept().await.unwrap();
        let mut asked = Vec::new();
        peer.read_to_end(&mut asked).await.unwrap();
        peer.write_all(&vec![7; ANSWER_BYTES]).await.unwrap();
        asked
    });

    // The port and the first bytes for it may arrive together.
    host.write_all(&[&request, b"capture".as_slice()].concat())
        .await
        .unwrap();
    host.shutdown().await.unwrap();
    let mut answer = Vec::new();
    host.read_to_end(&mut answer).await.unwrap();

    assert_eq!(answering.await.unwrap(), b"capture");
    assert_eq!(answer, vec![7; ANSWER_BYTES]);
    passing.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_request_for_no_port_or_a_silent_one_ends_the_connection() {
    let (server, unheard) = listening().await;
    drop(server);
    for (request, kind) in [
        ([0; 4], io::ErrorKind::InvalidInput),
        (unheard, io::ErrorKind::ConnectionRefused),
    ] {
        let (mut host, guest) = tokio::io::duplex(64);
        host.write_all(&request).await.unwrap();
        assert_eq!(forward(guest).await.unwrap_err().kind(), kind);
        let mut answer = Vec::new();
        host.read_to_end(&mut answer).await.unwrap();
        assert!(answer.is_empty(), "the host sees it closed");
    }
}

/// Only the host is served, each connection beside the others, until the
/// listener fails.
#[tokio::test]
async fn every_connection_from_the_host_is_passed_on_and_no_other_peers() {
    let (server, request) = listening().await;
    let (mut stranger, theirs) = tokio::io::duplex(64);
    let (mut idle, first) = tokio::io::duplex(64);
    let (mut host, second) = tokio::io::duplex(64);
    stranger.write_all(&request).await.unwrap();
    host.write_all(&[&request, b"hello".as_slice()].concat())
        .await
        .unwrap();
    let mut listener = VecDeque::from([(theirs, 3), (first, HOST_CID), (second, HOST_CID)]);

    let ended = serve(async || next(&mut listener)).await;

    assert_eq!(ended.kind(), io::ErrorKind::ConnectionAborted);
    let (mut peer, _from) = server.accept().await.unwrap();
    let mut heard = [0; 5];
    peer.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"hello", "one that says nothing holds up no other");
    let mut read = Vec::new();
    stranger.read_to_end(&mut read).await.unwrap();
    assert!(read.is_empty(), "a refused peer is dropped unread");
    idle.shutdown().await.unwrap();
}

/// A connection that cannot be passed on ends alone, and the log says why.
#[tokio::test]
async fn a_connection_that_fails_ends_alone_and_is_logged() {
    let capture = Capture::install();
    let (mut host, guest) = tokio::io::duplex(64);
    host.write_all(&[0; 4]).await.unwrap();
    let mut listener = VecDeque::from([(guest, HOST_CID)]);

    let ended = serve(async || next(&mut listener)).await;
    let mut answer = Vec::new();
    host.read_to_end(&mut answer).await.unwrap();

    assert_eq!(ended.kind(), io::ErrorKind::ConnectionAborted);
    assert!(answer.is_empty(), "the host sees it closed");
    let failed = capture.only("agent_loopback_failed");
    assert_eq!(failed.field("reason"), Some("invalid input parameter"));
}
