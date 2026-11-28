//! Complete logical mappings, of a workspace's files or of its volume's
//! chunks; private content stays in encrypted objects.
//!
//! ```text
//!   file page    entries: file | directory | symlink | remove, by path
//!   block page   blocks:  chunk index ─► one object, by index
//! ```
//!
//! A page lists entries or blocks, never both, and so does a manifest and
//! the chain it is applied over: a block manifest is the map of a volume, a
//! delta's blocks laid over its parent's.

use crate::durable_task::{DecisionDurableTaskVersion, PATH_MAX_BYTES};
use garde::Validate;
use serde::{Deserialize, Serialize};

/// One bounded file represented by immutable encrypted chunks in order.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointFile {
    /// Declared workspace-relative path; never followed during restoration.
    #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
    pub path: String,
    /// Ordinary file executable bit.
    #[garde(skip)]
    pub executable: bool,
    /// Logical length; empty files require no objects.
    #[garde(skip)]
    pub size: u64,
    /// Native chunk identities, in byte order.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub objects: Vec<String>,
}

/// Complete logical entry or explicit deletion relative to the retained base.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointEntry {
    /// Ordinary file; special files are never captured.
    #[cfg_attr(feature = "openapi", schema(value_type = TaggedCheckpointFile))]
    File(#[garde(dive)] CheckpointFile),
    /// An explicit directory, including empty directories.
    Directory {
        /// Workspace-relative directory path, including an otherwise empty directory.
        #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
        path: String,
    },
    /// A relative non-escaping symlink, validated against its parent natively.
    Symlink {
        /// Workspace-relative location at which the link is restored.
        #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
        path: String,
        /// Link destination relative to its parent, checked for workspace escape.
        #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_link))]
        target: String,
    },
    /// Explicit removal from the verified base, or from the parent a delta
    /// manifest is applied over.
    Remove {
        /// Workspace-relative base entry to remove, including any descendants.
        #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
        path: String,
    },
}

/// The tagged view retains the derived file fields and its closed-object rule.
/// Utoipa composes tuple variants with `allOf`, so the file member must also
/// recognize the discriminator that serde consumes before decoding the file.
#[cfg(feature = "openapi")]
#[derive(Debug)]
struct TaggedCheckpointFile;

#[cfg(feature = "openapi")]
impl utoipa::PartialSchema for TaggedCheckpointFile {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::{
            RefOr,
            schema::{ObjectBuilder, Schema, Type},
        };

        let mut schema = <CheckpointFile as utoipa::PartialSchema>::schema();
        if let RefOr::T(Schema::Object(object)) = &mut schema {
            object.properties.insert(
                "kind".to_owned(),
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .enum_values(Some(["file"]))
                    .into(),
            );
            object.required.push("kind".to_owned());
        }
        schema
    }
}

#[cfg(feature = "openapi")]
impl utoipa::ToSchema for TaggedCheckpointFile {}

impl CheckpointEntry {
    /// Common path for globally ordered native validation.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::File(file) => &file.path,
            Self::Directory { path } | Self::Symlink { path, .. } | Self::Remove { path } => path,
        }
    }
}

/// One chunk of a workspace's volume, held by one immutable encrypted object.
/// A chunk no block names holds zeros.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointBlock {
    /// The chunk's place in the volume, counted in whole chunks of its
    /// page's `block_bytes`; its byte offset fits the volume's 64-bit
    /// length.
    #[garde(range(max = u64::MAX / super::CHECKPOINT_BLOCK_BYTES))]
    pub index: u64,
    /// The chunk's plaintext length: its page's `block_bytes`, or less for
    /// a volume's last.
    #[garde(range(min = 1, max = super::CHECKPOINT_BLOCK_BYTES))]
    pub size: u64,
    /// SHA-256 of the chunk's plaintext, as its object was registered: with
    /// its length, the content a later full manifest registers again.
    #[garde(custom(super::digest))]
    pub sha256: String,
    /// Native chunk identity.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub object: String,
}

/// At most one mebibyte of the complete logical manifest.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPage {
    /// Zero-based immutable page position.
    #[garde(skip)]
    pub page_number: u32,
    /// Logical entries, bounded by complete serialized bytes.
    #[garde(dive)]
    pub entries: Vec<CheckpointEntry>,
    /// The chunks of a volume, in volume order. A page of files names none
    /// and writes none, so it reads as it always has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[garde(dive)]
    pub blocks: Vec<CheckpointBlock>,
    /// The bytes each chunk of the volume holds: what the volume was cut
    /// into when its workspace was first saved. A page that lists blocks
    /// names it, and no other page does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(custom(sized_blocks(&self.blocks)))]
    pub block_bytes: Option<u64>,
    /// Compatible private conversation objects; not independently selected history.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub history_objects: Vec<String>,
}

/// Publish one immutable manifest page with its exact digest.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPageInput {
    /// Existing run fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Current task version.
    #[garde(dive)]
    pub durable_task: DecisionDurableTaskVersion,
    /// Live writer pin.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub pin_id: String,
    /// Canonical SHA-256 of this complete page.
    #[garde(custom(super::digest))]
    pub digest: String,
    /// Bounded typed representation.
    #[garde(dive, custom(page_bound))]
    pub contents: CheckpointPage,
}

fn page_bound<C: ?Sized>(page: &CheckpointPage, context: &C) -> garde::Result {
    one_layout(page, context)?;
    if af_validate::serialized_within(page, super::CHECKPOINT_PAGE_BYTES) {
        Ok(())
    } else {
        Err(garde::Error::new("manifest page exceeds one mebibyte"))
    }
}

/// A page lists a workspace's files or its volume's chunks, never both.
///
/// # Errors
/// The page names entries and blocks.
pub fn one_layout<C: ?Sized>(page: &CheckpointPage, _context: &C) -> garde::Result {
    if page.entries.is_empty() || page.blocks.is_empty() {
        Ok(())
    } else {
        Err(garde::Error::new(
            "manifest page lists files and a volume's chunks",
        ))
    }
}

/// A page that lists blocks names the size its volume is cut into.
///
/// The size is one [`super::block_bytes_allowed`] admits, no block is longer
/// than it or placed past a 64-bit volume, and a page that lists no block
/// names no size.
///
/// # Errors
/// The page's blocks and its size disagree.
pub fn sized_blocks<C: ?Sized>(
    blocks: &[CheckpointBlock],
) -> impl FnOnce(&Option<u64>, &C) -> garde::Result + '_ {
    move |block_bytes, _context| match (*block_bytes, blocks.is_empty()) {
        (None, true) => Ok(()),
        (Some(bytes), false) if super::block_bytes_allowed(bytes) => {
            let fits =
                |block: &CheckpointBlock| block.size <= bytes && block.index <= u64::MAX / bytes;
            if blocks.iter().all(fits) {
                Ok(())
            } else {
                Err(garde::Error::new(
                    "a block is longer than its page's chunks",
                ))
            }
        }
        (Some(_), false) => Err(garde::Error::new(
            "a volume's chunks are a power of two from one sector to one object",
        )),
        (None, false) => Err(garde::Error::new("a page of blocks names no chunk size")),
        (Some(_), true) => Err(garde::Error::new(
            "a page without blocks names a chunk size",
        )),
    }
}

fn relative_path<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    if value.split('/').any(|part| matches!(part, "" | "." | ".."))
        || value.contains('\\')
        || value.chars().any(char::is_control)
    {
        Err(garde::Error::new("expected a safe relative path"))
    } else {
        Ok(())
    }
}

fn relative_link<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    if value.starts_with('/') || value.contains('\\') || value.chars().any(char::is_control) {
        Err(garde::Error::new("expected a relative symlink"))
    } else {
        Ok(())
    }
}
