//! Destination scope for HTTP tools, independent of sandbox networking.

use serde::{Deserialize, Serialize};

/// Which public HTTPS destinations HTTP tools may reach.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpEgress {
    /// Block public destinations except the optional package registry preset.
    #[default]
    Restricted,
    /// Reach public destinations, subject to address, credential and request restrictions.
    Public,
}

/// Curated server-side package, container, toolchain (`mise`), and source hosts
/// admitted under the `Packages` egress preset.
///
/// Each entry is an exact host; subdomains and redirects require their own entry.
pub const PACKAGE_MANAGER_DOMAINS: [&str; 51] = [
    // JavaScript / TypeScript / Node
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "jsr.io",
    "deno.land",
    "bun.sh",
    "get.pnpm.io",
    "nodejs.org",
    // Python
    "pypi.org",
    "files.pythonhosted.org",
    // Rust
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "static.rust-lang.org",
    "sh.rustup.rs",
    // Go
    "proxy.golang.org",
    "sum.golang.org",
    "go.dev",
    "dl.google.com",
    "storage.googleapis.com",
    // Ruby / JVM / .NET / PHP / Elixir
    "rubygems.org",
    "index.rubygems.org",
    "repo1.maven.org",
    "repo.maven.apache.org",
    "plugins.gradle.org",
    "api.nuget.org",
    "packagist.org",
    "repo.packagist.org",
    "hex.pm",
    "repo.hex.pm",
    // Linux OS packages & Terraform
    "deb.debian.org",
    "security.debian.org",
    "archive.ubuntu.com",
    "security.ubuntu.com",
    "dl-cdn.alpinelinux.org",
    "registry.terraform.io",
    // GitHub, GitHub Container Registry, Docker Hub, and mise runtime toolchains
    "github.com",
    "api.github.com",
    "githubusercontent.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
    "ghcr.io",
    "pkg-containers.githubusercontent.com",
    "registry-1.docker.io",
    "auth.docker.io",
    "index.docker.io",
    "hub.docker.com",
    "production.cloudflare.docker.com",
    "mise.jdx.dev",
    "mise-versions.jdx.dev",
];
