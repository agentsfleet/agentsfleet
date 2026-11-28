//! An absent chunk read from the saved generation the volume was restored
//! to: one object, checked by its source before a byte of it is used.
//!
//! A chunk its source refuses, or that is not the length of its place, ends
//! the volume closed: every later read, write and save is refused, so no
//! run goes on over a hole. A volume ended while a fetch still waits on its
//! source fails that fetch at once: a source that stalls holds no request,
//! and so no monitor, past the end of its sandbox.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use af_chunk_store::{BlockMap, ChunkSource, READ_WINDOW};
use futures_util::future::{Either, select};
use tokio::runtime::Handle;
use zeroize::Zeroizing;

use super::{State, Volume};
use crate::error::{Result, closed};

/// The event a chunk that failed its check is logged under.
const EVENT_CHUNK_REFUSED: &str = "checkpoint_chunk_refused";
/// The check a chunk of another length than its place failed.
const CHECK_LENGTH: &str = "length";

/// The saved generation a volume's absent chunks are read from.
#[derive(Debug, Clone)]
pub(super) struct Remote {
    /// Which object holds each chunk.
    pub(super) map: BlockMap,
    /// Where each object is read and checked.
    pub(super) source: Arc<dyn ChunkSource>,
    /// The runtime a read on the device's own thread waits on.
    pub(super) runtime: Handle,
}

/// One absent chunk and the object that holds it.
#[derive(Debug)]
pub(super) struct Wanted {
    pub(super) index: u64,
    object: String,
    remote: Remote,
    epoch: u64,
}

impl State {
    /// The object chunk `index` must be fetched from; none once the cache
    /// holds it. A chunk the generation leaves out holds zeros, as the cache
    /// already does, so it is the cache's from now on.
    pub(super) fn missing(&mut self, index: u64) -> Option<Wanted> {
        if self.present.holds(index) {
            return None;
        }
        let wanted = self.remote.as_ref().and_then(|remote| {
            Some(Wanted {
                index,
                object: remote.map.object(index)?.to_owned(),
                remote: remote.clone(),
                epoch: self.epoch,
            })
        });
        if wanted.is_none() {
            self.present.add(index);
        }
        wanted
    }

    /// Up to a window of the chunks still to fetch, in volume order.
    fn window(&mut self) -> Vec<Wanted> {
        let absent: Vec<u64> = (0..self.cache.chunks())
            .filter(|index| !self.present.holds(*index))
            .collect();
        let mut window = Vec::new();
        for index in absent {
            window.extend(self.missing(index));
            if window.len() == READ_WINDOW {
                break;
            }
        }
        window
    }
}

impl Volume {
    /// Fetches `wanted` on the calling thread, which is never one of the
    /// runtime's own: the device's queue, or a blocking thread.
    pub(super) fn fetch(&self, wanted: &Wanted) -> Result<()> {
        let source = &wanted.remote.source;
        let mut closing = self.closing.subscribe();
        let read = wanted.remote.runtime.block_on(async {
            let ended = pin!(closing.wait_for(|closed| *closed));
            match select(source.read(&wanted.object), ended).await {
                Either::Left((read, _)) => Some(read),
                Either::Right(_ended) => None,
            }
        });
        // Ended while its source still held the read: nothing is served.
        read.map_or_else(|| Err(closed()), |read| self.filled(wanted, read))
    }

    /// Fetches every chunk the cache still lacks, a window at a time, and
    /// lets the generation go once none is left: the volume then needs
    /// nothing of its source.
    ///
    /// # Errors
    /// A chunk was refused, which ends the volume closed, or the cache
    /// would not take one.
    pub async fn fill(&self) -> Result<()> {
        loop {
            let window = {
                let mut state = self.state();
                state.open()?;
                let window = state.window();
                if window.is_empty() {
                    state.remote = None;
                }
                window
            };
            let Some(first) = window.first() else {
                return Ok(());
            };
            let objects: Vec<String> = window.iter().map(|wanted| wanted.object.clone()).collect();
            match first.remote.source.read_window(&objects).await {
                Ok(read) => {
                    for (wanted, chunk) in window.iter().zip(read) {
                        self.filled(wanted, Ok(chunk))?;
                    }
                }
                Err(refused) => return self.filled(first, Err(refused)),
            }
        }
    }

    /// Puts what `read` answered for `wanted` in the cache, unless the
    /// volume was restored again meanwhile or another reader filled it.
    fn filled(
        &self,
        wanted: &Wanted,
        read: af_chunk_store::Result<Zeroizing<Vec<u8>>>,
    ) -> Result<()> {
        let chunk = match read {
            Ok(chunk) => chunk,
            Err(refused) => {
                self.refuse(wanted, refused.check().as_str(), refused.code().as_str());
                return Err(refused.into());
            }
        };
        let mut state = self.state();
        if state.epoch != wanted.epoch || state.present.holds(wanted.index) {
            return Ok(());
        }
        if state.cache.span(wanted.index).map(|(_, length)| length) != Some(chunk.len()) {
            drop(state);
            let code = af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE.as_str();
            self.refuse(wanted, CHECK_LENGTH, code);
            return Err(closed());
        }
        state.cache.put(wanted.index, &chunk)?;
        state.present.add(wanted.index);
        self.counted.fetched.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Ends the volume closed over the chunk `wanted` names, which failed
    /// `check`, unless it was restored again meanwhile.
    fn refuse(&self, wanted: &Wanted, check: &'static str, error_code: &'static str) {
        let mut state = self.state();
        if state.epoch == wanted.epoch {
            state.closed = true;
            self.closing.send_replace(true);
        }
        drop(state);
        let (object_id, event) = (wanted.object.as_str(), EVENT_CHUNK_REFUSED);
        tracing::warn!(object_id, check, error_code, event);
    }
}
