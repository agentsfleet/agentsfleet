//! The volume as the disk a block layer serves: each request answered on
//! the layer's own thread, before the next is taken.
//!
//! ```text
//!   In      read:  the chunk fetched and checked first when the cache lacks it
//!   Out     write: the chunk marked written; synced when the request says so
//!   Flush   the cache synced to the host's disk
//!   Discard refused: no layer offers a guest one (`docs/architecture/checkpoints.md`)
//!   grow    the cache lengthened; what it gains holds zeros and is no one's write
//! ```
//!
//! A read that waits on its chunk holds the requests behind it, so the
//! volume keeps none: it answers every submit on the calling thread and
//! never raises its signal.

use std::io::ErrorKind;

use super::Volume;
use crate::disk::{Completed, DiskBackend, DiskInfo, Request, Signal, Status, Submitted};
use crate::error::{Result, held, shorter};

/// The event a request the volume could not answer is logged under.
const EVENT_REQUEST_FAILED: &str = "volume_request_failed";
/// The names a refused request's operation is logged under.
const READ: &str = "read";
const WRITE: &str = "write";
const FLUSH: &str = "flush";
const DISCARD: &str = "discard";

impl Volume {
    /// Grows the volume to `bytes`. What it gains holds zeros, which no save
    /// reads as written.
    ///
    /// # Errors
    /// `bytes` is shorter than the volume, a quiesce is still held, or the
    /// cache would not lengthen.
    pub fn grow(&self, bytes: u64) -> Result<()> {
        let mut state = self.state();
        state.open()?;
        if state.held.is_some() {
            return Err(held());
        }
        let was = state.cache.bytes();
        if bytes < was {
            return Err(shorter(bytes, was));
        }
        // A last chunk that was short is longer now, so the next save
        // reads it again at its new length.
        let whole = was.is_multiple_of(state.cache.chunk_bytes());
        let short = (!whole).then(|| state.cache.chunks().saturating_sub(1));
        state.cache.lengthen(bytes)?;
        let chunks = state.cache.chunks();
        state.present.grow(chunks, true);
        state.written.grow(chunks, false);
        if let Some(last) = short.filter(|_| bytes > was) {
            state.written.add(last);
        }
        Ok(())
    }

    /// Serves `request`, a read's bytes into its own buffer.
    fn serve(&self, request: &mut Request) -> (&'static str, Result<()>) {
        match request {
            Request::In { offset, buf } => (READ, self.read(*offset, buf)),
            Request::Out { offset, buf, sync } => {
                let written = self.write(*offset, buf);
                let synced = if *sync {
                    Self::flush
                } else {
                    |_: &Self| Ok(())
                };
                (WRITE, written.and_then(|()| synced(self)))
            }
            Request::Flush => (FLUSH, Self::flush(self)),
            Request::Discard { .. } => {
                let unoffered = std::io::Error::from(ErrorKind::Unsupported);
                (DISCARD, Err(unoffered.into()))
            }
        }
    }
}

impl DiskBackend for Volume {
    fn disk_info(&self) -> DiskInfo {
        let state = self.state();
        DiskInfo {
            capacity_bytes: state.cache.bytes(),
            read_only: false,
            discard_alignment_bytes: state.cache.chunk_bytes(),
        }
    }

    fn resize_grow(&self, bytes: u64) -> Result<DiskInfo> {
        self.grow(bytes)?;
        Ok(self.disk_info())
    }

    /// Answered here, on the layer's thread: a refused request is logged
    /// by what it was, never by what it carried.
    fn submit(&self, token: u32, mut request: Request) -> Submitted {
        let (operation, served) = self.serve(&mut request);
        let status = match served {
            Ok(()) => Status::Done,
            Err(failure) => {
                let (error_code, event) = (failure.code().as_str(), EVENT_REQUEST_FAILED);
                tracing::warn!(operation, error_code, event);
                Status::Failed
            }
        };
        Submitted::Done(Completed {
            token,
            status,
            request,
        })
    }

    /// The volume keeps no request, so it has none to hand back.
    fn completions(&self, _out: &mut Vec<Completed>) {}

    fn signal(&self) -> &Signal {
        &self.signal
    }

    fn flush(&self) -> Result<()> {
        Self::flush(self)
    }

    fn detached(&self) {
        self.end();
    }

    fn closed(&self) -> bool {
        self.ended()
    }
}
