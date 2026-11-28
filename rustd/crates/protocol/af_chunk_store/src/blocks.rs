//! A block-format generation: which stored object holds each chunk of a
//! workspace's volume.
//!
//! ```text
//!   volume   chunk 0 │ chunk 1 │ chunk 2 │ …      each BLOCK_BYTES long
//!   map      0 ─► object a     2 ─► object c       a chunk it leaves out holds zeros
//!   delta    the chunks written since its parent, laid over the parent's map
//! ```

use std::collections::BTreeMap;

use af_wire::durable_task::CHECKPOINT_OBJECT_BYTES;

/// The bytes one chunk of a volume holds: 1 MiB, the cheapest of the three
/// sizes measured on every workload
/// (`docs/v2/reviews/m258-block-layer-spike.md`, Write amplification).
pub const BLOCK_BYTES: u64 = 1024 * 1024;

// A chunk is stored as one object, so it is never larger than one.
const _: () = assert!(BLOCK_BYTES <= CHECKPOINT_OBJECT_BYTES);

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
