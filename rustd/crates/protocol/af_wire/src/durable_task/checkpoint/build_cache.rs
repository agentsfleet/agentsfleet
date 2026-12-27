//! Deployment policy for the best-effort checkpoint build-cache tier.

use garde::Validate;
use serde::Deserialize;

/// Default build-cache byte ceiling (4 GiB), capped independently of required
/// workspace state.
// limit: FS09
pub const DEFAULT_BUILD_CACHE_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Default build-cache entry ceiling (200,000 entries). The workspace itself
/// has no count of its own.
// limit: FS09
pub const DEFAULT_BUILD_CACHE_MAX_ENTRIES: u32 = 200_000;
/// Default workspace directory names treated as best-effort build caches when
/// untracked by Git.
pub const DEFAULT_BUILD_CACHE_DIRECTORIES: &[&str] =
    &["target", "node_modules", ".venv", ".next", "dist", ".turbo"];

/// Checked numeric ceilings for the best-effort build-cache tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildCacheCaps {
    /// Whether untracked cache directories are separated into the build-cache tier.
    pub enabled: bool,
    /// Maximum logical bytes retained in the build-cache tier.
    pub max_bytes: u64,
    /// Maximum file entries retained in the build-cache tier.
    pub max_entries: u32,
}

impl BuildCacheCaps {
    /// Default ceilings matching [`BuildCacheSettings::default`].
    pub const DEFAULT: Self = Self {
        enabled: true,
        max_bytes: DEFAULT_BUILD_CACHE_MAX_BYTES,
        max_entries: DEFAULT_BUILD_CACHE_MAX_ENTRIES,
    };

    /// Logical byte allowance active for the build-cache tier; zero when disabled.
    #[must_use]
    pub const fn effective_max_bytes(self) -> u64 {
        if self.enabled { self.max_bytes } else { 0 }
    }

    /// Entry allowance active for the build-cache tier; zero when disabled.
    #[must_use]
    pub const fn effective_max_entries(self) -> u32 {
        if self.enabled { self.max_entries } else { 0 }
    }
}

impl Default for BuildCacheCaps {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `[durable_tasks.checkpoints.build_cache]` deployment configuration shared
/// between daemon verification and runner capture/trimming.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct BuildCacheSettings {
    /// Enable best-effort build-cache tier separation and deterministic trimming.
    #[garde(skip)]
    pub enabled: bool,
    /// Untracked directory names classified into the build-cache tier.
    // limit: FS09
    #[garde(inner(length(bytes, min = 1, max = 255), custom(cache_directory_name)))]
    pub directories: Vec<String>,
    /// Maximum logical bytes retained in the build-cache tier.
    #[garde(range(min = 1, max = i64::MAX.unsigned_abs()))]
    pub max_bytes: u64,
    /// Maximum file entries retained in the build-cache tier.
    #[garde(range(min = 1, max = i32::MAX.unsigned_abs()))]
    pub max_entries: u32,
}

impl Default for BuildCacheSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            directories: DEFAULT_BUILD_CACHE_DIRECTORIES
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            max_bytes: DEFAULT_BUILD_CACHE_MAX_BYTES,
            max_entries: DEFAULT_BUILD_CACHE_MAX_ENTRIES,
        }
    }
}

impl BuildCacheSettings {
    /// Numeric ceilings extracted for daemon validation and runner trimming.
    #[must_use]
    pub const fn caps(&self) -> BuildCacheCaps {
        BuildCacheCaps {
            enabled: self.enabled,
            max_bytes: self.max_bytes,
            max_entries: self.max_entries,
        }
    }
}

fn cache_directory_name<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    if matches!(value, "" | "." | ".." | ".git")
        || value.contains('/')
        || value.contains('\\')
        || value.chars().any(char::is_control)
    {
        Err(garde::Error::new(
            "expected a single safe non-.git directory name",
        ))
    } else {
        Ok(())
    }
}
