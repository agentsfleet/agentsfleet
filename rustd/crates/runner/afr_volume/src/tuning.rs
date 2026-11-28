//! What the runner's file chooses for every sandbox's volume, under
//! `[volume]`.

use af_chunk_store::ChunkBytes;

use crate::layer::Layer;

/// Which layer serves a sandbox's volume, and how a new workspace's volume
/// is cut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VolumeTuning {
    /// The layer every volume is served through.
    pub layer: Layer,
    /// How long each chunk of a new workspace's volume is. A restored
    /// workspace keeps the size it was first saved with.
    pub chunk_bytes: ChunkBytes,
}
