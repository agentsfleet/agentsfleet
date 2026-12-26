// Credential shape constants shared with the daemon. Every pattern here
// mirrors a declaration in `rustd/crates/daemon/afd_auth/` or `afd_tenant/`
// so a shape change on either side fails fast locally rather than silently
// degrading at runtime (RULE UFS).

// Standard compact JWS (three base64url segments separated by dots) for the
// OIDC `id_token` issued by Clerk and stored in `credentials.json`.
export const OIDC_TOKEN_PATTERN =
  /^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/;

// Mirrors `TENANT_API_KEY_PREFIX` in `rustd/crates/daemon/afd_auth/src/credential.rs`.
export const TENANT_API_KEY_PREFIX = "ak_" as const;

// The characters of `KeyId` in `rustd/crates/daemon/afd_tenant/src/apikey/name.rs`,
// an opaque identifier the provider assigns. How long one may be is the daemon's to say.
export const API_KEY_ID_PATTERN = /^[A-Za-z0-9_-]+$/;

// Refresh a stored OIDC `id_token` when it is within 60 seconds of expiry.
// not a limit: it renews early; nothing ends sooner
export const TOKEN_REFRESH_SKEW_MS = 60_000;
