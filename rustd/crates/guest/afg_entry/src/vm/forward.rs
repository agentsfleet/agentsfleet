//! The host's connections to a server on the guest's own `127.0.0.1`.
//!
//! The guest agent accepts each on [`LOOPBACK_PORT`](af_guest_wire::LOOPBACK_PORT),
//! outside the inner environment, whose processes share the guest's network.
//! The first bytes name the loopback port; what follows is copied both ways
//! until both ends are done.

use std::io;
use std::net::Ipv4Addr;

use af_guest_wire::{AgentStream, LOOPBACK_REQUEST_BYTES, loopback_port};
use tokio::io::{AsyncReadExt as _, copy_bidirectional_with_sizes};
use tokio::net::TcpStream;

use super::host_connection;

/// How much of each direction is copied at a time. Copying 8 MiB, about one
/// screenshot, took 6.6 ms at 8 KiB, 4.6 ms at 64 KiB, 5.5 ms at 256 KiB and
/// 5.6 ms at 1 MiB, measured over vsock on arm64 on Dec 26, 2026.
// limit: NEW
const COPY_BUFFER_BYTES: usize = 64 * 1024;

/// The event a listener that failed is logged under: no browser can be
/// reached after it.
const EVENT_LOOPBACK_CLOSED: &str = "agent_loopback_closed";
/// The event a passed-on connection that failed is logged under.
const EVENT_LOOPBACK_FAILED: &str = "agent_loopback_failed";

/// Passes on every connection from the host that `accept` answers, each on a
/// task of its own, and answers why the listener failed once it has.
pub(crate) async fn serve<S>(mut accept: impl AsyncFnMut() -> io::Result<(S, u32)>) -> io::Error
where
    S: AgentStream + 'static,
{
    loop {
        let host = match host_connection(&mut accept).await {
            Ok(host) => host,
            Err(reason) => {
                let (event, error_code) = (
                    EVENT_LOOPBACK_CLOSED,
                    af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                );
                tracing::warn!(event, error_code, %reason);
                return reason;
            }
        };
        tokio::spawn(async move {
            if let Err(reason) = forward(host).await {
                let event = EVENT_LOOPBACK_FAILED;
                tracing::debug!(event, %reason, "a connection to the guest's loopback ended");
            }
        });
    }
}

/// Reads the port `host` asks for and joins it to that port on `127.0.0.1`.
///
/// # Errors
/// The request names no port, nothing listens there, or either end broke off.
async fn forward(mut host: impl AgentStream) -> io::Result<()> {
    let mut request = [0; LOOPBACK_REQUEST_BYTES];
    host.read_exact(&mut request).await?;
    let port = loopback_port(request).ok_or(io::ErrorKind::InvalidInput)?;
    let mut server = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
    // A command and its answer are each smaller than a packet, so none may
    // wait to be joined with the next.
    server.set_nodelay(true)?;
    copy_bidirectional_with_sizes(&mut host, &mut server, COPY_BUFFER_BYTES, COPY_BUFFER_BYTES)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests;
