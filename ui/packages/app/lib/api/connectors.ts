import { z } from "zod";
import { request } from "./client";

// Organization-scoped Connectors API client (`/v1/tenants/me/connectors*`).
// The dashboard renders its cards from the published app list
// (`getConnectorCatalog`): each app's name, description and search keywords
// arrive from the backend, and nothing here re-declares them.
// Connecting is a redirect round-trip via `startConnect`, no token paste.
// Static vendor keys are workspace `custom_secret` sign-ins bound to their
// host rather than connectors. Reads return public metadata only.

export interface ConnectorConnectStart {
  // The provider authorize/install URL the browser is redirected to. Carries the
  // signed `state` that binds this organization and guards CSRF at the callback.
  install_url: string;
}

function withWorkspaceQuery(path: string, workspaceId?: string | null): string {
  if (!workspaceId) return path;
  return `${path}?workspace_id=${encodeURIComponent(workspaceId)}`;
}

// `provider` is an app id sourced from the catalog at runtime; encode it as a
// single path segment. The server action that reaches here re-validates the id's
// shape, and the backend is the authority on which providers exist.
const connectorPath = (provider: string): string =>
  `/v1/tenants/me/connectors/${encodeURIComponent(provider)}`;

export async function startConnect(
  provider: string,
  token: string,
  options?: { workspaceId?: string | null; traceparent?: string; signal?: AbortSignal },
): Promise<ConnectorConnectStart> {
  return request<ConnectorConnectStart>(
    withWorkspaceQuery(`${connectorPath(provider)}/connect`, options?.workspaceId),
    {
      method: "POST",
      ...(options?.signal ? { signal: options.signal } : {}),
      ...(options?.traceparent ? { headers: { traceparent: options.traceparent } } : {}),
    },
    token,
  );
}

export async function disconnectConnector(
  provider: string,
  token: string,
  workspaceId?: string | null,
): Promise<void> {
  return request<void>(
    withWorkspaceQuery(connectorPath(provider), workspaceId),
    { method: "DELETE" },
    token,
  );
}

// `GET /v1/tenants/me/connectors` returns one entry per app — the collection
// whose items are the per-provider status routes. `configured` is platform-side;
// `connected` is this organization's. A retired app is listed only while connected.

const catalog = z.array(z.object({
  id: z.string(),
  display_name: z.string(),
  description: z.string(),
  keywords: z.array(z.string()),
  retired: z.boolean(),
  configured: z.boolean(),
  connected: z.boolean(),
  label: z.string().nullable(),
  // Only an app reached over its own MCP server has this.
  mcp: z.object({
    resource: z.url({protocol: /^https$/}),
    token: z.object({
      header: z.string().nullish(),
      read_only: z.boolean(),
      hint: z.string(),
    }).nullish(),
  }).nullish(),
}));

export type ConnectorCatalogEntry = z.infer<typeof catalog>[number];

export async function getConnectorCatalog(
  token: string,
  workspaceId?: string | null,
): Promise<ConnectorCatalogEntry[]> {
  const value = await request<unknown>(
    withWorkspaceQuery("/v1/tenants/me/connectors", workspaceId),
    { method: "GET" },
    token,
  );
  return catalog.parse(value);
}
