//! A block-format generation: which stored object holds each chunk of a
//! workspace's volume.
//!
//! ```text
//!   volume   chunk 0 │ chunk 1 │ chunk 2 │ …      each BLOCK_BYTES long
//!   map      0 ─► object a     2 ─► object c       a chunk it leaves out holds zeros
//!   delta    the chunks written since its parent, laid over the parent's map
//! ```

use std::collections::BTreeMap;

use af_wire::durable_task::{CHECKPOINT_BLOCK_BYTES, CheckpointBlock};

/// The bytes one chunk of a volume holds: what a manifest's block names.
pub const BLOCK_BYTES: u64 = CHECKPOINT_BLOCK_BYTES;

/// Which stored object holds each chunk of a volume; a chunk it does not
/// name holds zeros.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockMap {
    chunks: BTreeMap<u64, String>,
}

impl BlockMap {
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
    fn from_iter<I: IntoIterator<Item = (u64, String)>>(iter: I) -> Self {
        Self {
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
}

impl ResolvedBlocks {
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

    /// Which object holds each chunk.
    #[must_use]
    pub fn map(&self) -> BlockMap {
        let named = self.chunks.values();
        named
            .map(|block| (block.index, block.object.clone()))
            .collect()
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
