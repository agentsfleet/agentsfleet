//! The disk: a sparse cache file, which of its chunks the host holds, which
//! were written since the last save, and the saved generation the rest are
//! read from.
//!
//! ```text
//!   present   the cache holds the chunk: read and written in place
//!   absent    its object is fetched and checked first; one the generation
//!             leaves out holds zeros, and nothing is fetched for it
//!   written   named by the next save, then cleared by its switch
//! ```
//!
//! Every call takes the one lock for as long as it reads or writes the cache,
//! and never across a fetch: a slow object stalls the request that waits for
//! it, not a save's switch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_chunk_store::ChunkBytes;
use af_core::id::Uuid7;

use crate::cache::Cache;
use crate::chunks::Chunks;
use crate::disk::Signal;
use crate::error::{Result, closed, held, past, reading};

mod disk;
mod fetch;
mod restore;
mod save;

use self::fetch::Remote;
pub use self::restore::Staged;
use self::save::Held;
pub use self::save::Quiesce;

/// One run's workspace volume.
#[derive(Debug)]
pub struct Volume {
    /// Where its cache is kept by name; a staged cache waits beside it.
    path: PathBuf,
    state: Mutex<State>,
    counted: Counters,
    /// What a disk raises for a request it kept; the volume keeps none.
    signal: Signal,
    /// Whether the volume ended closed, told to every fetch that waits on
    /// its source: a request blocked on a chunk fails at once, so no
    /// monitor waits on a disk that serves nothing more.
    closing: tokio::sync::watch::Sender<bool>,
}

/// Everything the lock guards.
#[derive(Debug)]
struct State {
    cache: Cache,
    /// The chunks the cache holds.
    present: Chunks,
    /// The chunks written since the last switch.
    written: Chunks,
    /// Where an absent chunk is read from.
    remote: Option<Remote>,
    /// The generation `written` is the difference from.
    base: Option<Uuid7>,
    /// The quiesce a save is reading.
    held: Option<Held>,
    /// Moves at each adoption and each new cut, so a fetch begun before
    /// one is dropped and a request cut before one is cut again.
    epoch: u64,
    /// The number the next quiesce takes.
    quiesces: u64,
    /// A chunk was refused: nothing more is served or saved.
    closed: bool,
}

/// What a volume has done, counted.
#[derive(Debug, Default)]
struct Counters {
    fetched: AtomicU64,
    chunk_reads: AtomicU64,
    flushes: AtomicU64,
    switches: AtomicU64,
}

/// What a volume has done since it was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counted {
    /// Chunks fetched from a saved generation: one object each.
    pub fetched: u64,
    /// Chunks a save read back out of the cache.
    pub chunk_reads: u64,
    /// Flushes the device asked for, each synced to the host's disk.
    pub flushes: u64,
    /// Generation switches.
    pub switches: u64,
}

/// One chunk's share of a request: which chunk, where its bytes sit on the
/// volume and in the request's buffer, and whether they are the whole chunk.
struct Part {
    index: u64,
    at: u64,
    from: usize,
    to: usize,
}

impl Volume {
    /// The volume the file at `path` holds whole, cut into chunks of
    /// `chunk`: every chunk is the host's.
    ///
    /// # Errors
    /// The file cannot be opened for reading and writing.
    pub fn open(path: &Path, chunk: ChunkBytes) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        let cache = Cache::over(file, chunk)?;
        let chunks = cache.chunks();
        Ok(Self {
            path: path.to_owned(),
            state: Mutex::new(State {
                cache,
                present: Chunks::all(chunks),
                written: Chunks::none(chunks),
                remote: None,
                base: None,
                held: None,
                epoch: 0,
                quiesces: 0,
                closed: false,
            }),
            counted: Counters::default(),
            signal: Signal::default(),
            closing: tokio::sync::watch::Sender::new(false),
        })
    }

    /// The volume's length, in bytes.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.state().cache.bytes()
    }

    /// How long each of its chunks is: what it was opened with, or what
    /// the generation it was restored to was saved with.
    #[must_use]
    pub fn chunk_bytes(&self) -> ChunkBytes {
        self.state().cache.chunk_size()
    }

    /// Cuts the volume into chunks of `chunk` from now on: a workspace
    /// first saved at another size than this runner's setting keeps the
    /// size it was saved with. Every chunk then counts as written, so the
    /// next save is whole.
    ///
    /// # Errors
    /// The volume ended closed, a quiesce is still held, or it still reads
    /// the generation it was restored from, whose chunks are named at the
    /// size it has.
    pub fn cut(&self, chunk: ChunkBytes) -> Result<()> {
        let mut state = self.state();
        state.open()?;
        if state.cache.chunk_size() == chunk {
            return Ok(());
        }
        if state.held.is_some() {
            return Err(held());
        }
        if state.remote.is_some() {
            return Err(reading());
        }
        state.cache.cut(chunk);
        let chunks = state.cache.chunks();
        state.present = Chunks::all(chunks);
        state.written = Chunks::all(chunks);
        state.base = None;
        state.epoch += 1;
        Ok(())
    }

    /// Whether a refused chunk ended it: its sandbox serves nothing more.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.state().closed
    }

    /// Ends the volume closed: its device has no server, or its sandbox is
    /// being ended, so nothing more is served or saved from it and every
    /// request waiting on a chunk fails now.
    pub(crate) fn end(&self) {
        self.state().closed = true;
        self.closing.send_replace(true);
    }

    /// What it has done since it was opened.
    #[must_use]
    pub fn counted(&self) -> Counted {
        Counted {
            fetched: self.counted.fetched.load(Ordering::Relaxed),
            chunk_reads: self.counted.chunk_reads.load(Ordering::Relaxed),
            flushes: self.counted.flushes.load(Ordering::Relaxed),
            switches: self.counted.switches.load(Ordering::Relaxed),
        }
    }

    /// Fills `into` from `offset`, fetching each chunk the cache lacks.
    ///
    /// # Errors
    /// The request reaches past the volume, a chunk was refused, or the
    /// cache would not read; nothing of a refused chunk reaches `into`.
    pub fn read(&self, offset: u64, into: &mut [u8]) -> Result<()> {
        'cut: loop {
            let (epoch, parts) = self.parts(offset, into.len())?;
            for part in parts {
                let state = self.present(part.index)?;
                if state.epoch != epoch {
                    continue 'cut;
                }
                let slice = into.get_mut(part.from..part.to).unwrap_or_default();
                state.cache.read(part.at, slice)?;
            }
            return Ok(());
        }
    }

    /// Writes `from` at `offset` and marks each chunk it touches written. A
    /// chunk written only in part is fetched first, and one a held quiesce
    /// fixed is kept for it as it stood.
    ///
    /// # Errors
    /// As [`Volume::read`], or the cache would not take the write.
    pub fn write(&self, offset: u64, from: &[u8]) -> Result<()> {
        'cut: loop {
            let (epoch, parts) = self.parts(offset, from.len())?;
            for part in parts {
                let mut state = self.writable(&part)?;
                if state.epoch != epoch {
                    continue 'cut;
                }
                let slice = from.get(part.from..part.to).unwrap_or_default();
                state.keep(part.index)?;
                state.cache.write(part.at, slice)?;
                state.present.add(part.index);
                state.written.add(part.index);
            }
            return Ok(());
        }
    }

    /// Has every write reach the host's disk before it returns.
    ///
    /// # Errors
    /// The volume ended closed, or the cache would not sync.
    pub fn flush(&self) -> Result<()> {
        let state = self.state();
        state.open()?;
        state.cache.sync()?;
        self.counted.flushes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// The state, with chunk `index` in the cache.
    fn present(&self, index: u64) -> Result<MutexGuard<'_, State>> {
        loop {
            let mut state = self.state();
            state.open()?;
            let Some(wanted) = state.missing(index) else {
                return Ok(state);
            };
            drop(state);
            self.fetch(&wanted)?;
        }
    }

    /// The state, ready to take `part`: its chunk in the cache, unless the
    /// write replaces the whole of it and no held quiesce needs it kept.
    fn writable(&self, part: &Part) -> Result<MutexGuard<'_, State>> {
        loop {
            let mut state = self.state();
            state.open()?;
            let whole = state.cache.span(part.index) == Some((part.at, part.to - part.from));
            if whole && !state.keeps(part.index) {
                return Ok(state);
            }
            let Some(wanted) = state.missing(part.index) else {
                return Ok(state);
            };
            drop(state);
            self.fetch(&wanted)?;
        }
    }

    /// Each chunk's share of `length` bytes at `offset`, as the volume is
    /// cut now, and the epoch that cut holds for.
    fn parts(&self, offset: u64, length: usize) -> Result<(u64, Vec<Part>)> {
        let (epoch, bytes, chunk) = {
            let state = self.state();
            (state.epoch, state.cache.bytes(), state.cache.chunk_bytes())
        };
        let wide = u64::try_from(length).unwrap_or(u64::MAX);
        let end = offset
            .checked_add(wide)
            .filter(|end| *end <= bytes)
            .ok_or_else(|| past(offset, wide, bytes))?;
        let mut parts = Vec::new();
        let mut at = offset;
        while at < end {
            let index = at / chunk;
            let next = index.saturating_add(1).saturating_mul(chunk).min(end);
            let from = usize::try_from(at - offset).unwrap_or(usize::MAX);
            let to = usize::try_from(next - offset).unwrap_or(usize::MAX);
            parts.push(Part {
                index,
                at,
                from,
                to,
            });
            at = next;
        }
        Ok((epoch, parts))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Nothing panics while the lock is held, so a poisoned one still
        // holds a whole value.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    /// Nothing, while the volume serves.
    fn open(&self) -> Result<()> {
        if self.closed { Err(closed()) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests;
