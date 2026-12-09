//! Synchronous in-place catalog builder helpers for unit tests.

use std::sync::Arc;

use af_chunk_store::Change;
use af_wire::durable_task::{CHECKPOINT_FILE_KIND, CheckpointTier};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{Catalog, described, descriptor};
use crate::{
    Result,
    recovery::{
        files::Workspace,
        names::{EveryNameItsOwnFile, SecondNames},
        tree::walk,
    },
};

impl Catalog {
    /// The catalog of the tree `root` holds, walked in place.
    pub(in crate::recovery) fn build(
        root: Option<&Arc<Workspace>>,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        stop: &CancellationToken,
    ) -> Result<Self> {
        Self::build_naming(root, history, base_paths, stop, &mut EveryNameItsOwnFile)
    }

    /// As [`Self::build`], asking `names` once per file how its name is saved.
    pub(in crate::recovery) fn build_naming(
        root: Option<&Arc<Workspace>>,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        stop: &CancellationToken,
        names: &mut dyn SecondNames,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        if let Some(root) = root {
            walk(root, stop, names, &mut |change| {
                match change {
                    Change::Entry(entry) => catalog.add_entry(entry, None)?,
                    Change::Chunk { key, bytes } if catalog.packing(&key) => {
                        if let Some(bundle) =
                            catalog.pack(&key, &bytes, CheckpointTier::Required)?
                        {
                            catalog.add_bundle(
                                CheckpointTier::Required,
                                described(bundle, CHECKPOINT_FILE_KIND),
                            );
                        }
                    }
                    Change::Chunk { key, bytes } => {
                        catalog.add_chunk(&key, descriptor(&bytes, CHECKPOINT_FILE_KIND))?;
                    }
                }
                Ok(true)
            })?;
            catalog.close_file()?;
            if let Some(bundle) = catalog.required_packer.finish() {
                catalog.add_bundle(
                    CheckpointTier::Required,
                    described(bundle, CHECKPOINT_FILE_KIND),
                );
            }
        }
        catalog.finish(
            history,
            base_paths,
            af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
        )
    }
}
