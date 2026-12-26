//! The guest's two vsock ports: the agent's own, and the one that passes the
//! host on to a server on the guest's `127.0.0.1`.

use std::io;

use af_guest_wire::{AGENT_PORT, LOOPBACK_PORT};
use tokio_vsock::{VMADDR_CID_ANY, VsockAddr, VsockListener, VsockStream};

use super::{forward, host_connection};
use crate::error::Result;

/// Hands each connection from the host to `session`, one after another, and
/// passes those on the second port on beside it, until the agent's listener
/// fails.
///
/// # Errors
/// A port could not be listened on, or `session` failed.
pub(super) async fn serve(mut session: impl AsyncFnMut(VsockStream) -> Result<()>) -> Result<()> {
    let listener = VsockListener::bind(VsockAddr::new(VMADDR_CID_ANY, AGENT_PORT))?;
    let passed_on = VsockListener::bind(VsockAddr::new(VMADDR_CID_ANY, LOOPBACK_PORT))?;
    let passing = forward::serve(async || accepted(&passed_on).await);
    let serving = async {
        let mut accept = async || accepted(&listener).await;
        while let Ok(stream) = host_connection(&mut accept).await {
            session(stream).await?;
        }
        Ok(())
    };
    tokio::pin!(serving);
    tokio::select! {
        served = &mut serving => served,
        // Only a server on the guest's loopback is out of reach then.
        _failed = passing => serving.await,
    }
}

/// The next connection on `listener`, with the context identifier of its peer.
async fn accepted(listener: &VsockListener) -> io::Result<(VsockStream, u32)> {
    let (stream, peer) = listener.accept().await?;
    Ok((stream, peer.cid()))
}
