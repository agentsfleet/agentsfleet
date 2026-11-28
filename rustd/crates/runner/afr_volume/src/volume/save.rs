//! A save's view of the volume: one switch under the pause, then each fixed
//! chunk read as it stood at that instant.
//!
//! ```text
//!   switch(parent)   written ─► fixed for this save; a fresh record begins
//!                    parent is the volume's base ─► the written chunks alone
//!                    otherwise ─► every chunk: the save is whole
//!   write, after     a fixed chunk not yet kept is copied aside first
//!   chunk(q, index)  the copy when one was kept, the cache otherwise
//!   release(q, id)   committed ─► id is the base the next save is a delta on
//!                    not ─► the fixed chunks are written again
//! ```
//!
//! The switch reads no chunk: it moves a record and makes one empty file. A
//! whole save leaves out each chunk that holds only zeros, as a restore
//! reads a chunk its generation leaves out.

use std::path::Path;
use std::sync::atomic::Ordering;

use af_core::id::Uuid7;
use zeroize::Zeroizing;

use super::{State, Volume};
use crate::cache::Cache;
use crate::chunks::Chunks;
use crate::error::{Result, held, released};

/// What one save reads: the chunks its switch fixed, and the generation
/// they are the difference from, when they are.
#[derive(Debug)]
pub struct Quiesce {
    ticket: Ticket,
    parent: Option<Uuid7>,
    chunks: Vec<u64>,
    /// How long each chunk was when the switch fixed them.
    chunk_bytes: u64,
}

/// A quiesce's number and whether it fixed the whole volume: what a chunk's
/// read names it by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ticket {
    number: u64,
    whole: bool,
}

impl Quiesce {
    /// The generation its chunks are the difference from; none when they
    /// are the whole volume.
    #[must_use]
    pub const fn parent(&self) -> Option<&Uuid7> {
        self.parent.as_ref()
    }

    /// The chunks it fixed, in volume order.
    #[must_use]
    pub fn chunks(&self) -> &[u64] {
        &self.chunks
    }

    /// The bytes of the chunks it fixed.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        u64::try_from(self.chunks.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(self.chunk_bytes)
    }

    /// How long each chunk it fixed is, the volume's last aside.
    #[must_use]
    pub const fn chunk_bytes(&self) -> u64 {
        self.chunk_bytes
    }

    /// What a chunk's read names it by.
    pub(crate) const fn ticket(&self) -> Ticket {
        self.ticket
    }
}

/// The quiesce a save is reading, as the volume holds it.
#[derive(Debug)]
pub(super) struct Held {
    number: u64,
    /// The chunks written before the switch: written again when the save
    /// does not commit.
    taken: Chunks,
    /// The chunks the save reads.
    fixed: Chunks,
    /// The fixed chunks copied aside before a later write changed them.
    kept: Chunks,
    /// Where they were copied.
    aside: Cache,
}

impl State {
    /// Whether a held quiesce fixed chunk `index` and holds no copy of it.
    pub(super) fn keeps(&self, index: u64) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| held.fixed.holds(index) && !held.kept.holds(index))
    }

    /// Copies chunk `index`, which the cache holds, aside for the held
    /// quiesce that fixed it, before a write changes it.
    pub(super) fn keep(&mut self, index: u64) -> Result<()> {
        if !self.keeps(index) || !self.present.holds(index) {
            return Ok(());
        }
        let chunk = self.cache.chunk(index)?;
        if let Some(held) = self.held.as_mut() {
            held.aside.put(index, &chunk)?;
            held.kept.add(index);
        }
        Ok(())
    }
}

impl Volume {
    /// Fixes what a save reads and begins a fresh record of what is written:
    /// the chunks written since `parent` when it is the generation the
    /// volume was last saved or restored as, every chunk otherwise.
    ///
    /// # Errors
    /// The volume ended closed, a quiesce is still held, or the file its
    /// kept chunks wait in could not be made.
    pub fn switch(&self, parent: Option<&Uuid7>) -> Result<Quiesce> {
        let beside = self.path.parent().unwrap_or_else(|| Path::new("."));
        let aside = tempfile::tempfile_in(beside)?;
        let mut state = self.state();
        state.open()?;
        if state.held.is_some() {
            return Err(held());
        }
        let aside = Cache::empty(aside, state.cache.bytes(), state.cache.chunk_size())?;
        let chunks = state.cache.chunks();
        let delta = parent.filter(|parent| state.base.as_ref() == Some(*parent));
        let taken = state.written.take();
        let fixed = if delta.is_some() {
            taken.clone()
        } else {
            Chunks::all(chunks)
        };
        state.quiesces += 1;
        let quiesce = Quiesce {
            ticket: Ticket {
                number: state.quiesces,
                whole: delta.is_none(),
            },
            parent: delta.cloned(),
            chunks: fixed.each().collect(),
            chunk_bytes: state.cache.chunk_bytes(),
        };
        state.held = Some(Held {
            number: state.quiesces,
            taken,
            fixed,
            kept: Chunks::none(chunks),
            aside,
        });
        self.counted.switches.fetch_add(1, Ordering::Relaxed);
        Ok(quiesce)
    }

    /// Chunk `index` as it stood when `ticket`'s quiesce was switched; none
    /// when the save is whole and the chunk holds only zeros.
    ///
    /// # Errors
    /// The quiesce is not held, the chunk was refused by the generation it
    /// is still read from, or the cache would not read.
    pub(crate) fn chunk(&self, ticket: Ticket, index: u64) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let chunk = loop {
            let mut state = self.state();
            state.open()?;
            let held = state
                .held
                .as_ref()
                .filter(|held| held.number == ticket.number);
            let held = held.ok_or_else(released)?;
            if held.kept.holds(index) {
                break held.aside.chunk(index)?;
            }
            if let Some(wanted) = state.missing(index) {
                drop(state);
                self.fetch(&wanted)?;
                continue;
            }
            if ticket.whole && !state.cache.may_hold_data(index) {
                return Ok(None);
            }
            break state.cache.chunk(index)?;
        };
        self.counted.chunk_reads.fetch_add(1, Ordering::Relaxed);
        let zeros = ticket.whole && chunk.iter().all(|byte| *byte == 0);
        Ok((!zeros).then_some(chunk))
    }

    /// Ends `quiesce`. `committed` names the generation its save committed,
    /// which the next save is then a delta on; with none, what it fixed
    /// counts as written again.
    ///
    /// # Errors
    /// The quiesce is not the one held.
    pub fn release(&self, quiesce: &Quiesce, committed: Option<&Uuid7>) -> Result<()> {
        let mut state = self.state();
        let number = quiesce.ticket.number;
        let held = state.held.take_if(|held| held.number == number);
        let held = held.ok_or_else(released)?;
        match committed {
            Some(generation) => state.base = Some(generation.clone()),
            None => state.written.merge(&held.taken),
        }
        Ok(())
    }
}
