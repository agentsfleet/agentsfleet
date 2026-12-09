//! A saved tree's objects read a window ahead of the file that takes them.
//!
//! ```text
//!   objects, in manifest order   a1 a2 a3 B │ c1 c2 c3 D │ …
//!   one window                   read together, at most READ_WINDOW in flight
//!   chunk(a1) … chunk(a3)        a chunked file takes its objects in order
//!   slice(B, 0, 40), slice(B, 40, 12)
//!                                packed files take their bytes from the one
//!                                bundle they share, read once
//! ```
//!
//! A window spans files, so a tree of small files reads as many at once as
//! one large file does, and each file still takes its objects in order. The
//! next window is read only once every object of the last was taken, so a
//! restore holds one window of plaintext and the bundle it slices, no more.
//!
//! Only a bundle is read once for the run of packed files that share it: a
//! chunked file may name one object twice, as content-addressed chunks of
//! equal bytes do, and takes it twice.

use std::collections::VecDeque;
use std::io;

use af_chunk_store::{ChunkSource, READ_WINDOW, Resolved};
use zeroize::Zeroizing;

use crate::error::Result;

/// Why a window's answer is not one a restore lands.
const UNEVEN_WINDOW: &str = "a window answered other than one chunk for each object";
const NO_OBJECT: &str = "a file names more objects than its tree does";
const OUT_OF_ORDER: &str = "a file took an object other than the next one its tree names";
const PAST_BUNDLE: &str = "a packed file reaches past the end of its bundle";

/// The objects a restore reads, in manifest order.
type Objects<'a> = Box<dyn Iterator<Item = &'a String> + Send + 'a>;

/// A tree's objects, read from its source a window at a time.
pub(super) struct Ahead<'a> {
    source: &'a dyn ChunkSource,
    /// Every object no window has named yet.
    unread: Objects<'a>,
    /// What the last window read and no file has taken, with its object.
    read: VecDeque<(&'a String, Zeroizing<Vec<u8>>)>,
    /// The bundle the last packed file sliced, kept for the next one.
    bundle: Option<(&'a String, Zeroizing<Vec<u8>>)>,
}

impl<'a> Ahead<'a> {
    /// The objects `tree`'s files name, to be read from `source` in
    /// [`Resolved::read_order`].
    pub(super) fn new(tree: &'a Resolved, source: &'a dyn ChunkSource) -> Self {
        let objects = tree.read_order();
        Self {
            source,
            unread: Box::new(objects),
            read: VecDeque::new(),
            bundle: None,
        }
    }

    /// The plaintext of `object`, the next one a chunked file takes.
    ///
    /// # Errors
    /// A read of its window failed, the window answered other than one chunk
    /// for each object, or the tree names another object next or none.
    pub(super) async fn chunk(&mut self, object: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.take(object).await.map(|(_, plaintext)| plaintext)
    }

    /// The `length` bytes at `offset` in `bundle`: a packed file's content.
    ///
    /// # Errors
    /// The bundle would not read, is not the next object the tree names, or
    /// ends before `offset + length`.
    pub(super) async fn slice(
        &mut self,
        bundle: &str,
        offset: u32,
        length: u32,
    ) -> Result<Zeroizing<Vec<u8>>> {
        if self
            .bundle
            .as_ref()
            .is_none_or(|(held, _)| held.as_str() != bundle)
        {
            let read = self.take(bundle).await?;
            self.bundle = Some(read);
        }
        let start = usize::try_from(offset).map_err(|_overflow| invalid(PAST_BUNDLE))?;
        let length = usize::try_from(length).map_err(|_overflow| invalid(PAST_BUNDLE))?;
        self.bundle
            .as_ref()
            .and_then(|(_, plaintext)| plaintext.get(start..start.checked_add(length)?))
            .map(|bytes| Zeroizing::new(bytes.to_vec()))
            .ok_or_else(|| invalid(PAST_BUNDLE))
    }

    /// The next object's plaintext, once it is `object`.
    async fn take(&mut self, object: &str) -> Result<(&'a String, Zeroizing<Vec<u8>>)> {
        if self.read.is_empty() {
            let window: Vec<&'a String> = self.unread.by_ref().take(READ_WINDOW).collect();
            let names: Vec<String> = window.iter().map(|&id| id.clone()).collect();
            let read = self.source.read_window(&names).await?;
            if read.len() != window.len() {
                return Err(invalid(UNEVEN_WINDOW));
            }
            self.read = window.into_iter().zip(read).collect();
        }
        let (id, plaintext) = self.read.pop_front().ok_or_else(|| invalid(NO_OBJECT))?;
        if id.as_str() != object {
            return Err(invalid(OUT_OF_ORDER));
        }
        Ok((id, plaintext))
    }
}

/// A window no restore lands, saying why.
fn invalid(why: &'static str) -> crate::Error {
    io::Error::new(io::ErrorKind::InvalidData, why).into()
}
