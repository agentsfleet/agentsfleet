//! What the guest does with the connections its two ports answer, whatever
//! they are carried over.

use std::io;

use af_guest_wire::AgentStream;

use super::{forward, host_connection};
use crate::error::Result;

/// Hands each connection from the host that `accept` answers to `session`, one
/// after another, and passes on those `accept_passed` answers beside it, until
/// the agent's listener fails.
///
/// # Errors
/// `session` failed.
pub(super) async fn serve<S, P>(
    mut accept: impl AsyncFnMut() -> io::Result<(S, u32)>,
    accept_passed: impl AsyncFnMut() -> io::Result<(P, u32)>,
    mut session: impl AsyncFnMut(S) -> Result<()>,
) -> Result<()>
where
    P: AgentStream + 'static,
{
    let passing = forward::serve(accept_passed);
    let serving = async {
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

#[cfg(test)]
#[path = "serving_tests.rs"]
mod tests;
