//! A volume's bytes on the host: one sparse file, read and written in place,
//! and cut into chunks of the size its workspace was first saved with.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt as _;

use af_chunk_store::ChunkBytes;
use rustix::fs::SeekFrom;
use zeroize::Zeroizing;

/// One sparse file holding a volume of `bytes`, cut into chunks of `chunk`.
#[derive(Debug)]
pub(crate) struct Cache {
    file: File,
    bytes: u64,
    chunk: ChunkBytes,
}

impl Cache {
    /// `file`, as a volume of the length it has, cut into chunks of `chunk`.
    pub(crate) fn over(file: File, chunk: ChunkBytes) -> io::Result<Self> {
        let bytes = file.metadata()?.len();
        Ok(Self { file, bytes, chunk })
    }

    /// `file` made a volume of `bytes`, every byte of it zero, cut into
    /// chunks of `chunk`.
    pub(crate) fn empty(file: File, bytes: u64, chunk: ChunkBytes) -> io::Result<Self> {
        file.set_len(0)?;
        file.set_len(bytes)?;
        Ok(Self { file, bytes, chunk })
    }

    /// The volume's length.
    pub(crate) const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// How long each chunk of the volume is.
    pub(crate) const fn chunk_size(&self) -> ChunkBytes {
        self.chunk
    }

    /// How long each chunk of the volume is, in bytes.
    pub(crate) const fn chunk_bytes(&self) -> u64 {
        self.chunk.get()
    }

    /// How many chunks the volume is, its last one short when its length is
    /// no whole number of them.
    pub(crate) const fn chunks(&self) -> u64 {
        self.bytes.div_ceil(self.chunk.get())
    }

    /// Where chunk `index` starts and how long it is; nothing past the
    /// volume.
    pub(crate) fn span(&self, index: u64) -> Option<(u64, usize)> {
        let start = index.checked_mul(self.chunk.get())?;
        let length = self.bytes.checked_sub(start)?.min(self.chunk.get());
        (length > 0).then_some((start, usize::try_from(length).ok()?))
    }

    /// Lengthens the volume to `bytes`; what it gains holds zeros.
    pub(crate) fn lengthen(&mut self, bytes: u64) -> io::Result<()> {
        self.file.set_len(bytes)?;
        self.bytes = bytes;
        Ok(())
    }

    /// Cuts the volume into chunks of `chunk` from now on.
    pub(crate) const fn cut(&mut self, chunk: ChunkBytes) {
        self.chunk = chunk;
    }

    /// Fills `into` from `offset`.
    pub(crate) fn read(&self, offset: u64, into: &mut [u8]) -> io::Result<()> {
        self.file.read_exact_at(into, offset)
    }

    /// Writes `from` at `offset`.
    pub(crate) fn write(&self, offset: u64, from: &[u8]) -> io::Result<()> {
        self.file.write_all_at(from, offset)
    }

    /// The whole of chunk `index`.
    pub(crate) fn chunk(&self, index: u64) -> io::Result<Zeroizing<Vec<u8>>> {
        let (start, length) = self.span(index).ok_or_else(past)?;
        let mut chunk = Zeroizing::new(vec![0; length]);
        self.read(start, &mut chunk)?;
        Ok(chunk)
    }

    /// Writes `chunk` as the whole of chunk `index`, which it must be.
    pub(crate) fn put(&self, index: u64, chunk: &[u8]) -> io::Result<()> {
        let (start, length) = self.span(index).ok_or_else(past)?;
        if chunk.len() != length {
            return Err(io::Error::new(io::ErrorKind::InvalidData, WRONG_LENGTH));
        }
        self.write(start, chunk)
    }

    /// Whether chunk `index` may hold a byte that is not zero: false only
    /// when the file system says the whole of it is a hole.
    pub(crate) fn may_hold_data(&self, index: u64) -> bool {
        let Some((start, length)) = self.span(index) else {
            return false;
        };
        let end = start.saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        match rustix::fs::seek(&self.file, SeekFrom::Data(start)) {
            Ok(data) => data < end,
            // Nothing but a hole from here to the end of the file.
            Err(rustix::io::Errno::NXIO) => false,
            // A file system that cannot say holds what a read finds.
            Err(_unsupported) => true,
        }
    }

    /// Has every write reach the disk before it returns.
    pub(crate) fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }
}

/// Why a chunk of another length than its place is refused.
const WRONG_LENGTH: &str = "a chunk is not the length of its place in the volume";

/// A chunk past the end of the volume.
fn past() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the chunk lies past the end of the volume",
    )
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
    )]

    use af_chunk_store::{BLOCK_BYTES, ChunkBytes};

    use super::Cache;

    /// A volume one and a half chunks long reads, writes and cuts its short
    /// last chunk as it does a whole one, and refuses what lies past it.
    #[test]
    fn a_volume_cuts_a_short_last_chunk_and_refuses_what_lies_past_it() {
        let bytes = BLOCK_BYTES + BLOCK_BYTES / 2;
        let chunk = ChunkBytes::default();
        let mut cache = Cache::empty(tempfile::tempfile().unwrap(), bytes, chunk).unwrap();
        let half = usize::try_from(BLOCK_BYTES / 2).unwrap();

        assert_eq!((cache.bytes(), cache.chunks()), (bytes, 2));
        assert_eq!(cache.span(1), Some((BLOCK_BYTES, half)));
        assert_eq!(cache.span(2), None);
        assert!(!cache.may_hold_data(2), "nothing lies past the volume");
        cache.put(1, &vec![7; half]).unwrap();
        assert_eq!(cache.chunk(1).unwrap().as_slice(), vec![7; half]);
        assert!(cache.may_hold_data(1), "a written chunk holds data");
        assert!(cache.put(1, &[7; 3]).is_err(), "a chunk of another length");
        assert!(cache.put(2, &[7; 3]).is_err(), "a chunk past the volume");
        cache.chunk(2).unwrap_err();
        cache.sync().unwrap();
        let reopened = Cache::over(tempfile::tempfile().unwrap(), chunk).unwrap();
        assert_eq!(reopened.chunks(), 0);
        // Cut smaller, the same bytes are more chunks, each read whole.
        let quarter = ChunkBytes::new(BLOCK_BYTES / 4).unwrap();
        cache.cut(quarter);
        assert_eq!((cache.chunk_size(), cache.chunks()), (quarter, 6));
        assert_eq!(cache.chunk(4).unwrap().as_slice(), vec![7; half / 2]);
        cache.lengthen(2 * BLOCK_BYTES).unwrap();
        assert_eq!((cache.bytes(), cache.chunks()), (2 * BLOCK_BYTES, 8));
        assert_eq!(cache.chunk(7).unwrap().as_slice(), vec![0; half / 2]);
    }
}
