import { request } from "./client";
import type { SECRET_KIND, SecretKind, SignInShape } from "./secrets-types";

// Workspace secret vault. The plaintext body stays opaque — never returned
// on read — and list reads project non-secret metadata directly from the
// stored columns without decrypting any row.

interface SecretBase {
  name: string;
  /** Epoch milliseconds — `vault.secrets.created_at`, serialized as int64. */
  created_at: string;
  /** Active fleets restricted from this secret; empty means all fleets inherit it. */
  restricted_fleets?: SecretFleet[];
}

/** One active fleet restricted from a workspace secret. */
export interface SecretFleet {
  id: string;
  name: string;
}

export type Secret =
  | ({ kind: typeof SECRET_KIND.provider_key; provider: string; model?: string } & SecretBase)
  | ({
      kind: typeof SECRET_KIND.custom_endpoint;
      provider: string;
      model?: string;
      base_url?: string;
    } & SecretBase)
  | ({
      kind: typeof SECRET_KIND.custom_secret;
      host?: string;
      shape?: SignInShape;
    } & SecretBase)
  | ({ kind: typeof SECRET_KIND.platform_key } & SecretBase)
  | ({ kind: typeof SECRET_KIND.webhook_secret } & SecretBase)
  | ({ kind: typeof SECRET_KIND.connection } & SecretBase)
  | ({ kind: typeof SECRET_KIND.encryption_key } & SecretBase)
  | ({ kind: typeof SECRET_KIND.unplaceable } & SecretBase);

export interface SecretListResponse {
  secrets: Secret[];
}

export interface CreateSecretBody {
  name: string;
  kind: SecretKind;
  data: Record<string, unknown>;
}

export async function listSecrets(
  workspaceId: string,
  token: string,
): Promise<SecretListResponse> {
  return request<SecretListResponse>(
    `/v1/workspaces/${workspaceId}/secrets`,
    { method: "GET" },
    token,
  );
}

export async function createSecret(
  workspaceId: string,
  body: CreateSecretBody,
  token: string,
): Promise<{ name: string }> {
  return request<{ name: string }>(
    `/v1/workspaces/${workspaceId}/secrets`,
    { method: "POST", body: JSON.stringify(body) },
    token,
  );
}

/**
 * Replace a stored secret's whole body — `PUT …/secrets/{name}` with
 * `{ data }`. Replacement is total and keeps the stored kind unchanged.
 */
export async function replaceSecret(
  workspaceId: string,
  name: string,
  data: Record<string, unknown>,
  token: string,
): Promise<{ name: string }> {
  return request<{ name: string }>(
    `/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(name)}`,
    { method: "PUT", body: JSON.stringify({ data }) },
    token,
  );
}

export async function deleteSecret(
  workspaceId: string,
  name: string,
  token: string,
): Promise<void> {
  return request<void>(
    `/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(name)}`,
    { method: "DELETE" },
    token,
  );
}
