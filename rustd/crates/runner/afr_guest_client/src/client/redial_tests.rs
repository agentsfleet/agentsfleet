//! A link a park closed is dialled again, once, by the next call.
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

use std::io;
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream};

use super::Client;
use super::route::AgentRoute;
use super::{tests::answer, tests::answer_spawn, tests::nothing_listed};
use crate::{GuestAgent as _, ProcessEvent, Spawn};
use af_guest_wire::AgentStream;
use af_guest_wire::{Ending, Sizes};

const BROWSER_PORT: u16 = 9223;

/// How long a test waits for anything that should be prompt.
const PATIENCE: Duration = Duration::from_secs(10);
/// Bytes each in-memory stream buffers: more than any line here.
const DUPLEX_BYTES: usize = 64 * 1024;

/// A route handing out prepared streams in order, then refusing.
#[derive(Debug)]
struct Prepared(Mutex<Vec<DuplexStream>>);

#[async_trait::async_trait]
impl AgentRoute for Prepared {
    async fn dial(&self) -> io::Result<Box<dyn AgentStream>> {
        let mut left = self.0.lock().expect("no dial panicked");
        let next = (!left.is_empty()).then(|| left.remove(0));
        next.map(|stream| Box::new(stream) as Box<dyn AgentStream>)
            .ok_or_else(|| io::Error::from(io::ErrorKind::ConnectionRefused))
    }
}

#[derive(Debug)]
struct WithBrowser {
    agent: Prepared,
    browser: Mutex<Option<DuplexStream>>,
}

#[async_trait::async_trait]
impl AgentRoute for WithBrowser {
    async fn dial(&self) -> io::Result<Box<dyn AgentStream>> {
        self.agent.dial().await
    }

    async fn dial_loopback(&self, port: u16) -> io::Result<Box<dyn AgentStream>> {
        assert_eq!(port, BROWSER_PORT);
        self.browser
            .lock()
            .expect("the route was not poisoned")
            .take()
            .map(|stream| Box::new(stream) as Box<dyn AgentStream>)
            .ok_or_else(|| io::Error::from(io::ErrorKind::ConnectionRefused))
    }
}

#[tokio::test]
async fn a_browser_port_uses_a_separate_stream_from_the_guest_control_link() {
    let (agent, agent_far) = tokio::io::duplex(DUPLEX_BYTES);
    let (browser, mut browser_far) = tokio::io::duplex(DUPLEX_BYTES);
    let client = Client::dial(
        WithBrowser {
            agent: Prepared(Mutex::new(vec![agent])),
            browser: Mutex::new(Some(browser)),
        },
        Sizes::DEFAULT,
    )
    .await
    .expect("connected guest agent");
    let mut link = client
        .dial_loopback(BROWSER_PORT)
        .await
        .expect("connected browser");
    browser_far
        .write_all(b"DevTools")
        .await
        .expect("sent browser data");
    let mut result = [0; 8];
    link.read_exact(&mut result)
        .await
        .expect("read browser data");
    assert_eq!(&result, b"DevTools");

    let mut agent = BufReader::new(agent_far);
    let hosts = "127.0.0.1 localhost\n93.184.216.34 example.org\n";
    let (updated, call) = tokio::join!(
        client.hosts(hosts),
        answer(&mut agent, serde_json::Value::Null)
    );
    updated.expect("the original host map call still completes");
    assert_eq!(
        call.get("method").and_then(serde_json::Value::as_str),
        Some(af_guest_wire::protocol::METHOD_HOSTS)
    );
    assert_eq!(
        call.get("params"),
        Some(&serde_json::json!({"file": hosts}))
    );
}

#[tokio::test]
async fn guest_routes_without_a_port_transport_refuse_the_requested_port() {
    let (agent, _agent_far) = tokio::io::duplex(DUPLEX_BYTES);
    let routed = Client::dial(Prepared(Mutex::new(vec![agent])), Sizes::DEFAULT)
        .await
        .expect("connected guest agent");
    let (agent, _agent_far) = tokio::net::UnixStream::pair().expect("a socket pair");
    let fixed = Client::over(agent, PATIENCE, Sizes::DEFAULT);
    for client in [routed, fixed] {
        let refused = client
            .dial_loopback(BROWSER_PORT)
            .await
            .err()
            .expect("no port transport");
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported);
    }
}

// Value: protects=a parked VM's guest agent link comes back for the next call, and work the old
// link carried is never reported finished; fails_when=a closed link stays closed, the client
// redials more than once, or the old process reads anything but interrupted;
// seam=real Client over in-memory streams; no_claim=the guest agent resuming the old process.
#[tokio::test]
async fn test_the_agent_link_redials_after_a_park() {
    let (first, first_far) = tokio::io::duplex(DUPLEX_BYTES);
    let (second, second_far) = tokio::io::duplex(DUPLEX_BYTES);
    let client = Client::dial(Prepared(Mutex::new(vec![first, second])), Sizes::DEFAULT)
        .await
        .expect("the first dial answers");
    let mut far = BufReader::new(first_far);
    let sleep = Spawn::program("sleep");
    let (spawned, ()) = tokio::join!(client.spawn(&sleep), answer_spawn(&mut far, 1));
    let mut process = spawned.expect("the first link started a process");

    // The VM parks: its end of the first link goes away.
    drop(far);
    let ended = tokio::time::timeout(PATIENCE, process.events.recv())
        .await
        .expect("the old link's process ended promptly");
    let mut far = BufReader::new(second_far);
    let (listed, call) = tokio::join!(client.list_dir("."), answer(&mut far, nothing_listed()));
    drop(far);
    let after = tokio::time::timeout(PATIENCE, client.list_dir("."))
        .await
        .expect("a refused dial fails promptly");

    assert_eq!(
        ended,
        Some(ProcessEvent::Ended {
            ending: Ending::Interrupted,
            output_abandoned: false
        })
    );
    assert_eq!(
        process.events.recv().await,
        None,
        "interrupted exactly once"
    );
    assert_eq!(
        call.get("method").and_then(serde_json::Value::as_str),
        Some(af_guest_wire::protocol::METHOD_LIST_DIR)
    );
    assert_eq!(
        listed.expect("the redialled link answers").entries,
        Vec::new()
    );
    let refused = after.expect_err("a second closed link fails the call");
    assert!(
        refused
            .to_string()
            .contains("the guest agent connection closed"),
        "{refused}"
    );
}
