//! The guest's two vsock ports: the agent's own, and the one that passes the
//! host on to a server on the guest's `127.0.0.1`.

use std::io;

use af_guest_wire::{AGENT_PORT, LOOPBACK_PORT};
use tokio_vsock::{VMADDR_CID_ANY, VsockAddr, VsockListener, VsockStream};

use super::serving;
use crate::error::Result;

/// Listens on both ports, and serves them as [`serving::serve`] says.
///
/// # Errors
/// A port could not be listened on, or `session` failed.
pub(super) async fn serve(session: impl AsyncFnMut(VsockStream) -> Result<()>) -> Result<()> {
    let listener = VsockListener::bind(VsockAddr::new(VMADDR_CID_ANY, AGENT_PORT))?;
    let passed_on = VsockListener::bind(VsockAddr::new(VMADDR_CID_ANY, LOOPBACK_PORT))?;
    serving::serve(
        async || accepted(&listener).await,
        async || accepted(&passed_on).await,
        session,
    )
    .await
}

/// The next connection on `listener`, with the context identifier of its peer.
async fn accepted(listener: &VsockListener) -> io::Result<(VsockStream, u32)> {
    let (stream, peer) = listener.accept().await?;
    Ok((stream, peer.cid()))
}
