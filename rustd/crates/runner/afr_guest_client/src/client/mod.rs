//! The supervisor's end of the guest agent link.
//!
//! One link task owns the stream, the calls awaiting an answer and the sender
//! of every open process's events; a [`Client`] encodes its call as a line in
//! its own task, hands it to the link through a channel and waits on a
//! one-shot reply. When the stream closes, every waiting call
//! fails and every open process ends `Interrupted` — once, because the link
//! drops each sender as it ends it.
//!
//! The stream is whatever the client's [`AgentRoute`] dials. A call that finds
//! the link closed dials once more and goes over the new link; a call already
//! sent is never sent again, since the guest agent may have run it. Processes
//! the old link carried stay `Interrupted`: the guest agent that ran them ended
//! them with its connection.
//!
//! A process's events that go before its ending was read kill it, so a caller
//! that leaves mid-command — a cancelled tool call — leaves nothing running.
//!
//! At most [`CALLS_AT_ONCE`] calls are with the guest agent; the others wait
//! their turn, however many a step asks for, and are never refused.
//!
//! Every call has a deadline, which starts at its turn. A guest agent that stops answering — stopped,
//! wedged, its sandbox frozen — fails the call and gives up the link with it,
//! so the supervisor is never left waiting on a sandbox that will not speak.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::value::RawValue;
use tokio::net::UnixStream;
use tokio::sync::{Mutex, Semaphore, oneshot};

use af_guest_wire::Sizes;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{decoded, request};

mod call;
mod connect;
mod flush;
mod guest_agent;
mod link;
pub mod route;
mod tree;

use self::call::{Call, CallIds, Reply};
use self::link::{Linked, start};
use self::route::AgentRoute;
use af_guest_wire::AgentStream;

/// A call too long for the guest agent to read, refused before it is sent: the
/// guest agent would answer it by closing the connection.
const DETAIL_TOO_LONG: &str = "the call is longer than the guest agent reads";

/// How many calls the guest agent has at once.
///
/// The sandbox's processors and memory force it. A default sandbox has two
/// cores, and a call that waits for one behind too many others answers past
/// its deadline, which costs the whole link. An answer holds up to
/// [`af_guest_wire::protocol::MAX_READ_BYTES`] three times over on its way out
/// (the bytes, their base64 and the frame), so eight hold under 256 MiB of the
/// 2 GiB the sandbox shares with the fleet's own programs.
// limit: TL09
const CALLS_AT_ONCE: usize = 8;

/// A connection to one sandbox's guest agent.
///
/// Dropping it closes the connection, which ends every process it started.
#[derive(Debug)]
pub struct Client {
    /// What dials a link again when a call finds it closed; none for a link
    /// handed over connected, whose one stream was that one.
    route: Option<Box<dyn AgentRoute>>,
    /// The link calls go over now; replaced when a call finds it closed.
    link: Mutex<Linked>,
    ids: Arc<CallIds>,
    /// The turns of the calls the guest agent has now.
    turns: Semaphore,
    deadline: Duration,
    /// What both ends of the link hold to: the guest agent was started with the
    /// same.
    sizes: Sizes,
    /// True until this client has spawned tenant code, written/deleted a file,
    /// imported a tree, or resumed a parked disk.
    virgin: AtomicBool,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.link.get_mut().lost.cancel();
    }
}

impl Client {
    /// A client over a connected `stream` whose calls wait at most `deadline`,
    /// which dials no second link: once it closes, every call fails as the
    /// connection closed.
    pub(crate) fn over(stream: UnixStream, deadline: Duration, sizes: Sizes) -> Self {
        Self::linked(Box::new(stream), None, deadline, sizes)
    }

    /// A client whose first link runs over `stream`, and whose later ones
    /// over what `route` dials.
    fn linked(
        stream: Box<dyn AgentStream>,
        route: Option<Box<dyn AgentRoute>>,
        deadline: Duration,
        sizes: Sizes,
    ) -> Self {
        let ids = Arc::new(CallIds::default());
        let link = Mutex::new(start(stream, &ids, sizes));
        Self {
            route,
            link,
            ids,
            turns: Semaphore::new(CALLS_AT_ONCE),
            deadline,
            sizes,
            virgin: AtomicBool::new(true),
        }
    }

    /// Whether no tenant process, file mutation, or import has used this client yet.
    #[must_use]
    pub fn is_virgin(&self) -> bool {
        self.virgin.load(Ordering::Acquire)
    }

    /// Records that the guest environment or workspace has been used (for
    /// example on resume of a parked disk or any tenant action).
    pub fn mark_used(&self) {
        self.virgin.store(false, Ordering::Release);
    }

    /// The link a call goes over: the current one, or, when it was found
    /// closed, one dialled now. Callers that find it closed together dial
    /// once between them, as the first holds the lock while it dials.
    async fn live(&self) -> Result<Linked> {
        let mut current = self.link.lock().await;
        if !current.is_open() {
            let route = self.route.as_ref().ok_or_else(error::connection_lost)?;
            let stream = route.dial().await.map_err(error::redial_failed)?;
            *current = start(stream, &self.ids, self.sizes);
        }
        Ok(current.clone())
    }

    /// Sends one call at its turn and waits, from then until `deadline`, for
    /// the reply `wrap` routes back. A call past its deadline gives up the link: a guest agent
    /// that does not answer one call will not answer the next.
    async fn ask<P: Serialize + Sync, T: Send>(
        &self,
        deadline: Duration,
        method: &'static str,
        params: &P,
        wrap: impl FnOnce(oneshot::Sender<Result<T>>) -> Reply + Send,
    ) -> Result<T> {
        let id = self.ids.next();
        let line = request(id, method, params)?;
        // A frame the guest agent reads, and its delimiter.
        if line.len() > self.sizes.max_frame_bytes.saturating_add(1) {
            return Err(error::invalid_params(DETAIL_TOO_LONG));
        }
        // Nothing closes the turns, so the wait ends only with one.
        let _turn = self.turns.acquire().await;
        let deadline_at = tokio::time::Instant::now() + deadline;
        let Linked { calls, lost, .. } = tokio::time::timeout_at(deadline_at, self.live())
            .await
            .map_err(|_elapsed| error::unresponsive(method))??;
        let (reply, answer) = oneshot::channel();
        let call = Call {
            id,
            line,
            reply: wrap(reply),
        };
        let answered = tokio::time::timeout_at(deadline_at, async {
            tokio::select! {
                biased;
                () = lost.cancelled() => Err(error::connection_lost()),
                result = async {
                    calls.send(call).await.map_err(|_closed| error::connection_lost())?;
                    answer.await.map_err(|_closed| error::connection_lost())?
                } => result,
            }
        })
        .await;
        answered.unwrap_or_else(|_elapsed| {
            lost.cancel();
            Err(error::unresponsive(method))
        })
    }

    /// A call whose result is a value, decoded through the object-only gate:
    /// the guest agent shares its sandbox with tenant code.
    async fn fetch<P: Serialize + Sync, T: serde::de::DeserializeOwned + Send>(
        &self,
        method: &'static str,
        params: &P,
    ) -> Result<T> {
        let asked = self.ask(self.deadline, method, params, Reply::Value);
        let raw: Box<RawValue> = asked.await?;
        Ok(decoded(&raw)?)
    }

    /// A call answered with nothing but that it was done.
    async fn order<P: Serialize + Sync>(&self, method: &'static str, params: &P) -> Result<()> {
        let asked = self.ask(self.deadline, method, params, Reply::Value);
        asked.await.map(drop)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod invalidation_tests;

#[cfg(test)]
mod redial_tests;

#[cfg(test)]
mod turns_tests;
