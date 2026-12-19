/**
 * Custom OpenAI-compatible endpoint constants for the CLI.
 *
 * The `provider` id below mirrors the backend resolver
 * (`rustd/crates/daemon/afd_credential/src/provider/endpoint/mod.rs` →
 * `OPENAI_COMPATIBLE`): a self-managed secret whose JSON carries this provider
 * opts into a custom endpoint, where `base_url` is required (and
 * forbidden for every named provider). The CLI re-states the literal once here
 * — the `cli/` and `ui/` Bun projects do not share a module graph, so each side
 * mirrors the daemon in exactly one place (the same pattern `PROVIDER_MODE`
 * already follows in `constants/billing.ts`). Every reader — the secret-create
 * command, the option validator, and the tests — imports from here (RULE UFS).
 *
 * The secret JSON field keys match the `FIELD_API_KEY` / `FIELD_BASE_URL`
 * extraction in `rustd/crates/daemon/afd_vault/src/projection/mod.rs` (`api_key` /
 * `base_url`); the `custom`-flow flags compose a `{ provider, api_key,
 * base_url, model? }` object posted to the vault, so a non-https
 * `base_url` is rejected by a flag validator (exit 4, no
 * network call) while full SSRF validation stays server-side in that same
 * `endpoint/mod.rs`, which pairs the URL check with the may-this-provider-
 * carry-one check in one `resolve`.
 */

export const OPENAI_COMPATIBLE_PROVIDER = "openai-compatible" as const;

// Secret JSON field names (verbatim with the server-side resolver).
export const SECRET_FIELD_PROVIDER = "provider" as const;
export const SECRET_FIELD_API_KEY = "api_key" as const;
export const SECRET_FIELD_BASE_URL = "base_url" as const;
export const SECRET_FIELD_MODEL = "model" as const;
export const SECRET_FIELD_HOST = "host" as const;

export const SECRET_KIND_CUSTOM = "custom_secret" as const;
export const SECRET_KIND_PROVIDER_KEY = "provider_key" as const;
export const SECRET_KIND_CUSTOM_ENDPOINT = "custom_endpoint" as const;
export const SECRET_WRITABLE_KINDS = [
  SECRET_KIND_CUSTOM,
  SECRET_KIND_PROVIDER_KEY,
  SECRET_KIND_CUSTOM_ENDPOINT,
  "webhook_secret",
  "platform_key",
] as const;

// The only scheme a custom endpoint may use — checked client-side so a typo'd
// `http://` URL never reaches the network (the server-side guard re-checks and
// also rejects SSRF-unsafe hosts).
export const HTTPS_SCHEME_PREFIX = "https://" as const;
