//! A block-format generation: which stored object holds each chunk of a
//! workspace's volume.
//!
//! ```text
//!   volume   chunk 0 │ chunk 1 │ chunk 2 │ …      each the map's chunk size long
//!   map      0 ─► object a     2 ─► object c       a chunk it leaves out holds zeros
//!   delta    the chunks written since its parent, laid over the parent's map
//! ```
//!
//! A volume is cut once, when its workspace is first saved, and every
//! generation of its chain names that size: a restore cuts the volume the
//! way its generation was, whatever the restoring runner's own setting.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use af_wire::durable_task::{CHECKPOINT_BLOCK_BYTES, CheckpointBlock, block_bytes_allowed};

/// The bytes one chunk of a volume holds unless its runner's file says
/// otherwise, and the most any holds.
pub const BLOCK_BYTES: u64 = CHECKPOINT_BLOCK_BYTES;

/// How long one chunk of a volume is: a power of two from one sector to
/// one object, as a manifest's page is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkBytes(NonZeroU64);

impl ChunkBytes {
    /// A chunk of `bytes`, when a volume may be cut that way.
    #[must_use]
    pub const fn new(bytes: u64) -> Option<Self> {
        match NonZeroU64::new(bytes) {
            Some(held) if block_bytes_allowed(bytes) => Some(Self(held)),
            _other => None,
        }
    }

    /// The chunk's length.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl Default for ChunkBytes {
    /// [`BLOCK_BYTES`].
    fn default() -> Self {
        Self(NonZeroU64::new(BLOCK_BYTES).unwrap_or(NonZeroU64::MIN))
    }
}

/// Which stored object holds each chunk of a volume, and how long a chunk
/// is; a chunk it does not name holds zeros.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockMap {
    chunk: ChunkBytes,
    chunks: BTreeMap<u64, String>,
}

impl BlockMap {
    /// The map of a volume cut into chunks of `chunk`, naming none yet.
    #[must_use]
    pub const fn cut(chunk: ChunkBytes) -> Self {
        Self {
            chunk,
            chunks: BTreeMap::new(),
        }
    }

    /// How long each of its chunks is.
    #[must_use]
    pub const fn chunk_bytes(&self) -> ChunkBytes {
        self.chunk
    }

    /// Names `object` as what chunk `index` holds, in place of what it held.
    pub fn set(&mut self, index: u64, object: String) {
        self.chunks.insert(index, object);
    }

    /// The object chunk `index` holds; none when it holds zeros.
    #[must_use]
    pub fn object(&self, index: u64) -> Option<&str> {
        self.chunks.get(&index).map(String::as_str)
    }

    /// Every chunk it names with its object, in volume order.
    pub fn chunks(&self) -> impl Iterator<Item = (u64, &str)> {
        self.chunks
            .iter()
            .map(|(index, object)| (*index, object.as_str()))
    }
}

impl FromIterator<(u64, String)> for BlockMap {
    /// A map of chunks of [`BLOCK_BYTES`].
    fn from_iter<I: IntoIterator<Item = (u64, String)>>(iter: I) -> Self {
        Self {
            chunk: ChunkBytes::default(),
            chunks: iter.into_iter().collect(),
        }
    }
}

/// A block manifest resolved over its chain.
///
/// For each chunk the manifest or an ancestor names, it holds the block
/// that names it last: a later page's block replaces an earlier one's, as a
/// delta's chunk replaces its parent's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedBlocks {
    chunks: BTreeMap<u64, CheckpointBlock>,
    /// The chunk size the chain's pages name, once one named it.
    chunk: Option<ChunkBytes>,
}

impl ResolvedBlocks {
    /// Holds the chain to the chunk size a page of its blocks names.
    /// Whether it is one a volume may be cut into, and the one every
    /// earlier page named: a chain never mixes sizes.
    #[must_use]
    pub fn sized(&mut self, block_bytes: u64) -> bool {
        let Some(named) = ChunkBytes::new(block_bytes) else {
            return false;
        };
        *self.chunk.get_or_insert(named) == named
    }

    /// The chunk size the chain's pages name; none while no page listed a
    /// block.
    #[must_use]
    pub const fn chunk_bytes(&self) -> Option<ChunkBytes> {
        self.chunk
    }

    /// Lays `block` over what the chain named for its chunk.
    pub fn apply(&mut self, block: CheckpointBlock) {
        self.chunks.insert(block.index, block);
    }

    /// How many chunks the chain names.
    #[must_use]
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Whether the chain names no chunk.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// The bytes its chunks hold together; none when they pass what a
    /// 64-bit count holds.
    #[must_use]
    pub fn bytes(&self) -> Option<u64> {
        let sizes = self.chunks.values().map(|block| block.size);
        sizes.into_iter().try_fold(0_u64, u64::checked_add)
    }

    /// Every chunk the chain names, in volume order.
    pub fn blocks(&self) -> impl Iterator<Item = &CheckpointBlock> {
        self.chunks.values()
    }

    /// Which object holds each chunk, cut as the chain's pages name. A
    /// chain that names no chunk is cut at [`BLOCK_BYTES`], with nothing to
    /// read either way.
    #[must_use]
    pub fn map(&self) -> BlockMap {
        let mut map = BlockMap::cut(self.chunk.unwrap_or_default());
        for block in self.chunks.values() {
            map.set(block.index, block.object.clone());
        }
        map
    }
}

/// One saved volume, as the store that holds it names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBlocks {
    /// The generation its publication committed as.
    pub generation: u64,
    /// The map it resolves to, its chain applied.
    pub map: BlockMap,
}

#[cfg(test)]
mod tests {
    use super::BlockMap;

    /// A delta's block replaces its parent's for the same chunk, and the
    /// chain counts each chunk once at its latest length.
    #[test]
    fn a_later_block_replaces_an_earlier_one_for_its_chunk() {
        let block = |index, size, object: &str| af_wire::durable_task::CheckpointBlock {
            index,
            size,
            sha256: "0".repeat(64),
            object: object.to_owned(),
        };
        let mut chain = super::ResolvedBlocks::default();
        assert!(chain.is_empty());
        chain.apply(block(0, 4, "parent"));
        chain.apply(block(7, 4, "kept"));
        chain.apply(block(0, 2, "delta"));

        assert_eq!(chain.len(), 2);
        assert_eq!(chain.bytes(), Some(6));
        let sizes: Vec<_> = chain.blocks().map(|block| block.size).collect();
        assert_eq!(sizes, [2, 4]);
        assert_eq!(chain.map().object(0), Some("delta"));
        assert_eq!(chain.map().object(7), Some("kept"));
        assert_eq!(chain.chunk_bytes(), None);
        assert_eq!(chain.map().chunk_bytes().get(), super::BLOCK_BYTES);
    }

    /// A chain is held to the chunk size its first page of blocks names: a
    /// later page that names another, or a size no volume is cut into, is
    /// told apart, and the map is cut the chain's way.
    #[test]
    fn a_chain_keeps_the_chunk_size_it_was_first_saved_with() {
        use super::{BLOCK_BYTES, ChunkBytes, ResolvedBlocks};

        let mebibyte = 1024 * 1024;
        let mut chain = ResolvedBlocks::default();

        assert!(!chain.sized(3 * mebibyte), "no power of two");
        assert!(chain.sized(mebibyte));
        assert!(chain.sized(mebibyte), "the same size again");
        assert!(!chain.sized(BLOCK_BYTES), "another size in one chain");
        assert_eq!(chain.chunk_bytes(), ChunkBytes::new(mebibyte));
        assert_eq!(chain.map().chunk_bytes().get(), mebibyte);
        assert_eq!(ChunkBytes::new(0), None);
        assert_eq!(ChunkBytes::new(2 * BLOCK_BYTES), None);
        assert_eq!(ChunkBytes::default().get(), BLOCK_BYTES);
        let cut = BlockMap::cut(ChunkBytes::new(512).unwrap_or_default());
        assert_eq!(cut.chunk_bytes().get(), 512);
    }

    #[test]
    fn a_map_names_each_chunk_once_and_leaves_the_rest_zero() {
        let mut map: BlockMap = [(3, "c".to_owned()), (0, "a".to_owned())]
            .into_iter()
            .collect();
        map.set(3, "d".to_owned());

        assert_eq!(map.object(0), Some("a"));
        assert_eq!(map.object(3), Some("d"));
        assert_eq!(map.object(1), None, "an unnamed chunk holds zeros");
        assert_eq!(
            map.chunks().collect::<Vec<_>>(),
            [(0, "a"), (3, "d")],
            "chunks read in volume order"
        );
    }
}
