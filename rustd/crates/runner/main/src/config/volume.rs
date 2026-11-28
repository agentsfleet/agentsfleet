//! The `[volume]` section: which block layer serves every workspace's
//! volume, and how a new workspace's volume is cut into the chunks a save
//! publishes.
//!
//! The chunk size is a new workspace's alone. A restored workspace keeps
//! the size it was first saved with, on every runner, so no chain mixes
//! sizes and no restore is refused for a runner's setting (Indy, Nov 28,
//! 2026: "Keep the save's size").

use af_chunk_store::{BLOCK_BYTES, ChunkBytes};
use afr_volume::{Layer, VolumeTuning};
use garde::Validate;
use serde::Deserialize;

/// One mebibyte.
const MIB: u64 = 1024 * 1024;

/// Which layer serves a volume, and how long a new volume's chunks are.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct VolumeSection {
    /// The block layer every workspace's volume is served through.
    #[garde(skip)]
    pub layer: Layer,
    /// How long each chunk of a new workspace's volume is, in mebibytes: a
    /// power of two, at most the 8 MiB one stored object holds, and at
    /// least the one sector a block device addresses, which a mebibyte is.
    #[garde(custom(cuts_a_volume))]
    pub chunk_size_mib: u64,
}

impl Default for VolumeSection {
    fn default() -> Self {
        Self {
            layer: Layer::default(),
            chunk_size_mib: BLOCK_BYTES / MIB,
        }
    }
}

/// The chunk `mebibytes` long, when a volume may be cut into such chunks.
fn chunk(mebibytes: u64) -> Option<ChunkBytes> {
    ChunkBytes::new(mebibytes.checked_mul(MIB)?)
}

/// Whether a volume may be cut into chunks of `mebibytes`, by the rule a
/// manifest's page is held to.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde hands a custom rule its field and its context by reference"
)]
fn cuts_a_volume(mebibytes: &u64, _context: &()) -> garde::Result {
    chunk(*mebibytes).map(drop).ok_or_else(|| {
        garde::Error::new("a volume's chunk is a power of two of at most 8 mebibytes")
    })
}

impl VolumeSection {
    /// What the engine serves and cuts every new workspace's volume with.
    pub(super) fn tuning(self) -> VolumeTuning {
        VolumeTuning {
            layer: self.layer,
            // Validated before any section is read; the default stands in
            // for a value no validated file holds.
            chunk_bytes: chunk(self.chunk_size_mib).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
    )]

    use af_chunk_store::BLOCK_BYTES;
    use afr_volume::Layer;
    use garde::Validate as _;

    use super::{MIB, VolumeSection};

    /// A file that names nothing serves ublk in 8 MiB chunks; one that
    /// names a smaller power of two cuts new volumes that way, and one that
    /// names no power of two, nothing, or more than one object holds is
    /// refused before the runner boots.
    #[test]
    fn a_volumes_chunk_is_a_power_of_two_of_at_most_one_object() {
        let default = VolumeSection::default();
        default.validate().unwrap();
        assert_eq!(default.tuning().chunk_bytes.get(), BLOCK_BYTES);
        assert_eq!(default.tuning().layer, Layer::Ublk);
        for mebibytes in [1, 2, 4, 8] {
            let section = VolumeSection {
                chunk_size_mib: mebibytes,
                ..default
            };
            section.validate().unwrap();
            assert_eq!(section.tuning().chunk_bytes.get(), mebibytes * MIB);
        }
        for mebibytes in [0, 3, 16, u64::MAX] {
            let section = VolumeSection {
                chunk_size_mib: mebibytes,
                ..default
            };
            section.validate().unwrap_err();
        }
    }
}
