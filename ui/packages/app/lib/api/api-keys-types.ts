// The tenant API key shapes and sort order the settings surfaces share. Dependency-free on purpose: client components read these
// without pulling the transport.

export const API_KEY_SORTS = ["-created_at", "created_at", "-key_name", "key_name"] as const;

export type ApiKeySort = (typeof API_KEY_SORTS)[number];

export const DEFAULT_SORT: ApiKeySort = "-created_at";

// Mirrors the daemon's constants verbatim: Clerk user-scoped API keys carry
// the `ak_` prefix (`TENANT_API_KEY_PREFIX` in
// rustd/crates/daemon/afd_auth/src/credential.rs); and the
// sort allowlist above, `ApiKeySort` in rustd/crates/daemon/afd_tenant/src/apikey/sort.rs.
export const KEY_PREFIX = "ak_";
export const KEY_SUFFIX_REGEX = /^[0-9a-f]{4}$/;
/** The characters a key's name is made of. How many it may have is the daemon's to say. */
export const KEY_NAME_REGEX = /^[A-Za-z0-9_-]+$/;
