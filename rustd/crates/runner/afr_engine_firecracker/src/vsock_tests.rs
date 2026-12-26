#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::io;
use std::os::unix::fs::{MetadataExt as _, symlink};
use std::path::Path;
use std::time::Duration;

use afr_guest_client::AgentRoute as _;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixListener;
use tokio::task::JoinHandle;

use super::VsockRoute;

const SOCKET: &str = "v.sock";

/// How a monitor treats one dial.
#[derive(Debug, Clone, Copy)]
enum Reply {
    /// Accepts a dial for port 1024, then lets the guest speak; closes
    /// any other.
    Accept,
    /// Reads the request and closes without answering.
    Close,
    /// Reads the request and answers these bytes.
    Say(&'static [u8]),
    /// Takes one byte of the request and closes with the rest unread,
    /// which the kernel tells the dialler as a reset.
    Reset,
}

/// A monitor in `dir` under `name`, treating its dials one by one as
/// `script` says, then gone.
fn monitor(dir: &Path, name: &str, script: Vec<Reply>) -> JoinHandle<()> {
    let listener = UnixListener::bind(dir.join(name)).unwrap();
    tokio::spawn(async move {
        for reply in script {
            let (mut stream, _peer) = listener.accept().await.unwrap();
            if matches!(reply, Reply::Reset) {
                stream.read_u8().await.unwrap();
                continue;
            }
            let mut stream = BufReader::new(stream);
            let mut asked = String::new();
            stream.read_line(&mut asked).await.unwrap();
            match reply {
                Reply::Accept if asked == "CONNECT 1024\n" => {
                    stream.write_all(b"OK 1073741824\nlisted").await.unwrap();
                }
                Reply::Say(text) => stream.write_all(text).await.unwrap(),
                Reply::Accept | Reply::Close | Reply::Reset => {}
            }
        }
    })
}

/// A route to a guest in `jail`, with time enough for a monitor that is there
/// to answer. What one try is refused with is read through `dial_once`.
fn route(jail: &Path, port: u32) -> VsockRoute {
    let owner = jail.metadata().unwrap().uid();
    VsockRoute::new(jail.to_owned(), SOCKET, owner, port, Duration::from_secs(5))
}

#[tokio::test]
async fn test_a_dial_crosses_the_connect_handshake_and_refuses_an_unheard_port() {
    let jail = tempfile::tempdir().unwrap();
    let monitor = monitor(jail.path(), SOCKET, vec![Reply::Accept, Reply::Accept]);

    let mut served = route(jail.path(), 1024).dial().await.unwrap();
    let unheard = route(jail.path(), 1025).dial_once().await.err().unwrap();

    let mut said = [0; 6];
    served.read_exact(&mut said).await.unwrap();
    monitor.await.unwrap();
    assert_eq!(&said, b"listed");
    assert_eq!(unheard.kind(), io::ErrorKind::ConnectionRefused);
    assert!(
        unheard.to_string().contains("closed the connection"),
        "{unheard}"
    );
}

/// A server on the guest's own `127.0.0.1` is reached through the one port
/// that passes connections on, told which in the first four bytes.
#[tokio::test]
async fn a_loopback_dial_names_its_port_to_the_pass_through_on_the_same_monitor() {
    let jail = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(jail.path().join(SOCKET)).unwrap();
    let monitor = tokio::spawn(async move {
        let (stream, _peer) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut asked = String::new();
        stream.read_line(&mut asked).await.unwrap();
        stream.write_all(b"OK 1073741824\n").await.unwrap();
        let mut port = [0; 4];
        stream.read_exact(&mut port).await.unwrap();
        stream.write_all(b"DevTools").await.unwrap();
        // The next dial finds a guest that listens on no such port.
        drop(listener.accept().await.unwrap());
        (asked, port)
    });
    let route = route(jail.path(), 1024);

    let mut served = route.dial_loopback(9_222).await.unwrap();
    let mut said = [0; 8];
    served.read_exact(&mut said).await.unwrap();
    let refused = route.dial_loopback(9_222).await.err().unwrap();

    assert_eq!(&said, b"DevTools");
    let (asked, port) = monitor.await.unwrap();
    assert_eq!(asked, "CONNECT 1025\n");
    assert_eq!(port, [0, 0, 0x24, 0x06]);
    assert!(matches!(
        refused.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
    ));
}

/// A guest still booting has no listener, so its monitor closes the dial:
/// the route dials again, within the time it was given, until one is
/// accepted.
#[tokio::test]
async fn test_a_dial_retries_a_guest_that_is_not_listening_yet() {
    let jail = tempfile::tempdir().unwrap();
    let monitor = monitor(
        jail.path(),
        SOCKET,
        vec![Reply::Close, Reply::Close, Reply::Accept],
    );
    let mut served = route(jail.path(), 1024).dial().await.unwrap();

    let mut said = [0; 6];
    served.read_exact(&mut said).await.unwrap();
    monitor.await.unwrap();
    assert_eq!(&said, b"listed");
}

/// Anything but `OK <port>` is a refusal, whatever it says: another word,
/// a port that is no number, and an answer that never ends its line, which
/// is read only as far as an acceptance is long.
#[tokio::test]
async fn test_a_monitor_that_answers_anything_but_its_acceptance_refuses_the_dial() {
    let jail = tempfile::tempdir().unwrap();
    let monitor = monitor(
        jail.path(),
        SOCKET,
        vec![
            Reply::Say(b"NO 1024\n"),
            Reply::Say(b"OK port\n"),
            Reply::Say(b"an answer that never ends"),
        ],
    );
    let mut answers = Vec::new();

    for _dial in 0..3 {
        let refused = route(jail.path(), 1024).dial_once().await.err().unwrap();
        answers.push((refused.kind(), refused.to_string()));
    }

    monitor.await.unwrap();
    let refusal = io::ErrorKind::ConnectionRefused;
    assert_eq!(
        answers,
        [
            (
                refusal,
                "the guest's monitor answered \"NO 1024\"".to_owned()
            ),
            (
                refusal,
                "the guest's monitor answered \"OK port\"".to_owned()
            ),
            (
                refusal,
                "the guest's monitor answered \"an answer that\"".to_owned()
            ),
        ]
    );
}

/// A read that fails for any reason but the monitor closing the dial is
/// the dial's own error, not a refusal.
#[tokio::test]
async fn test_a_reset_connection_ends_the_dial_with_the_reset() {
    let jail = tempfile::tempdir().unwrap();
    let monitor = monitor(jail.path(), SOCKET, vec![Reply::Reset]);

    let reset = route(jail.path(), 1024).dial_once().await.err().unwrap();

    monitor.await.unwrap();
    assert_eq!(reset.kind(), io::ErrorKind::ConnectionReset, "{reset}");
}

/// A monitor that took over its jail swaps the socket's name for a link
/// to another guest's socket, or for a socket another user owns: the
/// root runner follows neither, and reaches no monitor but its own.
#[tokio::test]
async fn test_a_link_at_the_sockets_name_or_another_users_socket_is_never_dialled() {
    let jail = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let _monitor = monitor(other.path(), SOCKET, vec![Reply::Accept]);
    symlink(other.path().join(SOCKET), jail.path().join(SOCKET)).unwrap();
    symlink(other.path(), jail.path().join("out")).unwrap();
    let owner = jail.path().metadata().unwrap().uid();
    let within = Duration::from_millis(100);
    let from =
        |jail: &Path, socket, owner| VsockRoute::new(jail.to_owned(), socket, owner, 1024, within);

    let linked = from(jail.path(), SOCKET, owner).dial().await.err().unwrap();
    let through = from(jail.path(), "out/v.sock", owner).dial().await;
    let foreign = from(other.path(), SOCKET, owner + 1).dial().await;

    let (through, foreign) = (through.err().unwrap(), foreign.err().unwrap());

    assert_eq!(linked.raw_os_error(), Some(libc::ELOOP), "{linked}");
    assert_eq!(through.raw_os_error(), Some(libc::ELOOP), "{through}");
    assert_eq!(foreign.kind(), io::ErrorKind::PermissionDenied);
    assert!(foreign.to_string().contains("not a socket its monitor"));
}
