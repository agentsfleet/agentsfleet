//! Complete logical file mappings; private content stays in encrypted objects.

use crate::durable_task::{DecisionDurableTaskVersion, PATH_MAX_BYTES};
use garde::Validate;
use serde::{Deserialize, Serialize};

/// Whether a checkpoint file belongs to required workspace state or the
/// best-effort build-cache tier.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointTier {
    /// Required source and Git-tracked workspace files (default).
    #[default]
    Required,
    /// Untracked or ignored build outputs, capped and trimmed independently.
    BuildCache,
}

impl CheckpointTier {
    /// Whether this entry is in the default `required` tier.
    #[must_use]
    pub const fn is_required(&self) -> bool {
        matches!(self, Self::Required)
    }

    /// Whether this entry is in the best-effort `build_cache` tier.
    #[must_use]
    pub const fn is_build_cache(&self) -> bool {
        matches!(self, Self::BuildCache)
    }

    /// Registered plaintext object `kind` carrying bytes for this tier.
    #[must_use]
    pub const fn object_kind(self) -> &'static str {
        match self {
            Self::Required => super::CHECKPOINT_FILE_KIND,
            Self::BuildCache => super::CHECKPOINT_BUILD_CACHE_KIND,
        }
    }
}

/// One bounded file and where its bytes sit among immutable encrypted objects.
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
    /// Logical length; an empty file names no object.
    #[garde(skip)]
    pub size: u64,
    /// Required workspace state or best-effort build cache; defaults to `required`.
    #[serde(default, skip_serializing_if = "CheckpointTier::is_required")]
    #[garde(skip)]
    pub tier: CheckpointTier,
    /// Where the file's bytes are stored.
    #[garde(dive)]
    pub content: CheckpointContent,
}

/// Where one file's bytes are stored. A small file is packed: a slice of one
/// bundle that many small files share. A larger file is chunked into objects
/// of its own.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "storage", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointContent {
    /// The file's own chunk objects, in byte order; none for an empty file.
    Chunked {
        /// Native chunk identities, in byte order.
        #[garde(inner(
            length(bytes, min = 36, max = 36),
            pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
        ))]
        objects: Vec<String>,
    },
    /// The file's bytes at `offset` in one bundle object, `length` long.
    Packed {
        /// The bundle object holding the file among others.
        #[garde(
            length(bytes, min = 36, max = 36),
            pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
        )]
        bundle_object_id: String,
        /// Where the file starts in the bundle's plaintext.
        #[garde(skip)]
        offset: u32,
        /// How many plaintext bytes the file takes; its size.
        #[garde(skip)]
        length: u32,
    },
}

impl CheckpointContent {
    /// Every object the bytes are read from, in byte order: the one bundle
    /// for a packed file.
    #[must_use]
    pub fn objects(&self) -> &[String] {
        match self {
            Self::Chunked { objects } => objects,
            Self::Packed {
                bundle_object_id, ..
            } => std::slice::from_ref(bundle_object_id),
        }
    }
}

impl CheckpointFile {
    /// Every object the file's bytes are read from, in byte order: the one
    /// bundle for a packed file.
    #[must_use]
    pub fn objects(&self) -> &[String] {
        self.content.objects()
    }

    /// Whether the objects the file names hold exactly its bytes, given each
    /// object's plaintext size: a chunked file's objects add up to its size,
    /// none for an empty one, and a packed file's slice is its size and lies
    /// inside its bundle. Every sum is checked, so none wraps.
    #[must_use]
    pub fn fits(&self, plaintext_size: impl Fn(&str) -> Option<u64>) -> bool {
        match &self.content {
            CheckpointContent::Chunked { objects } => {
                objects
                    .iter()
                    .try_fold(0_u64, |sum, id| sum.checked_add(plaintext_size(id)?))
                    == Some(self.size)
            }
            CheckpointContent::Packed {
                bundle_object_id,
                offset,
                length,
            } => {
                let end = u64::from(*offset).checked_add(u64::from(*length));
                *length > 0
                    && u64::from(*length) == self.size
                    && end
                        .zip(plaintext_size(bundle_object_id))
                        .is_some_and(|(end, bundle)| end <= bundle)
            }
        }
    }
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
impl utoipa::ToSchema for TaggedCheckpointFile {
    /// The file member is inlined, so the schemas its fields name ride with it.
    fn schemas(
        schemas: &mut Vec<(
            String,
            utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
        )>,
    ) {
        <CheckpointFile as utoipa::ToSchema>::schemas(schemas);
    }
}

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
    /// Compatible private conversation objects; not independently selected history.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub history_objects: Vec<String>,
    /// True when optional build-cache entries were trimmed during capture so
    /// restores log a warning and proceed cleanly.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[garde(skip)]
    pub cache_trimmed: bool,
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

fn page_bound<C: ?Sized>(page: &CheckpointPage, _context: &C) -> garde::Result {
    if af_validate::serialized_within(page, super::CHECKPOINT_PAGE_BYTES) {
        Ok(())
    } else {
        Err(garde::Error::new("manifest page exceeds one mebibyte"))
    }
}

pub(super) fn relative_path<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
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
