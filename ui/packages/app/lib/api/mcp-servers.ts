import { z } from "zod";
import { request } from "./client";

const endpoint = z.url({ protocol: /^https$/ }).max(2048).refine(value => {
  const url = new URL(value);
  return !url.username && !url.password;
}, "Use a public HTTPS URL without credentials.");

const authKind = z.enum(["none", "bearer_secret", "header_secret"]);

const baseFields = z.object({
  display_name: z.string().trim().min(1).max(128),
  endpoint_url: endpoint,
  auth_kind: authKind,
  token: z.string().trim().min(1).nullable().optional(),
  auth_header: z.string().trim().min(1).nullable(),
  enabled: z.boolean(),
});

const createCredentialsMatch = (value: z.infer<typeof baseFields>) =>
  (value.auth_kind !== "none") === (typeof value.token === "string" && value.token.length > 0) &&
  (value.auth_kind === "header_secret") === (value.auth_header !== null);

const patchCredentialsMatch = (value: z.infer<typeof baseFields>) =>
  (value.auth_kind === "none" ? value.token == null : true) &&
  (value.auth_kind === "header_secret") === (value.auth_header !== null);

export const createMcpSchema = baseFields
  .extend({ slug: z.string().regex(/^[a-z0-9-]{1,32}$/) })
  .strict()
  .refine(createCredentialsMatch);

export const patchMcpSchema = z.union([
  baseFields.strict().refine(patchCredentialsMatch),
  baseFields
    .pick({ enabled: true })
    .extend({ display_name: baseFields.shape.display_name.optional() })
    .strict(),
]);

export type McpAuthKind = z.infer<typeof authKind>;
export type McpSettings = z.infer<typeof baseFields>;
export type McpCreate = z.infer<typeof createMcpSchema>;
export type McpPatch = z.infer<typeof patchMcpSchema>;
export type McpServer = {
  id: string;
  slug: string;
  display_name: string;
  endpoint_url: string;
  auth_kind: McpAuthKind;
  has_token: boolean;
  auth_header: string | null;
  enabled: boolean;
  etag: string;
  last_probed_at: string | null;
  last_probe_error: string | null;
};

export { sameMcpDestination } from "./mcp-destination";

function withWorkspaceQuery(path: string, workspace?: string | null): string {
  if (!workspace) return path;
  return `${path}?workspace_id=${encodeURIComponent(z.uuidv7().parse(workspace))}`;
}

function collection(workspace?: string | null) {
  return withWorkspaceQuery("/v1/tenants/me/mcp-servers", workspace);
}

function item(id: string, workspace?: string | null) {
  return withWorkspaceQuery(`/v1/tenants/me/mcp-servers/${z.uuidv7().parse(id)}`, workspace);
}

export async function listMcpServers(token: string, workspace?: string | null) {
  return request<{ items: McpServer[] }>(collection(workspace), { method: "GET" }, token);
}

export async function createMcpServer(data: McpCreate, token: string, workspace?: string | null) {
  return request<McpServer>(
    collection(workspace),
    { method: "POST", body: JSON.stringify(createMcpSchema.parse(data)) },
    token,
  );
}

export async function patchMcpServer(
  id: string,
  etag: string,
  data: McpPatch,
  token: string,
  workspace?: string | null,
) {
  return request<McpServer>(
    item(id, workspace),
    {
      method: "PATCH",
      headers: { "If-Match": z.string().regex(/^"\d+"$/).parse(etag) },
      body: JSON.stringify(patchMcpSchema.parse(data)),
    },
    token,
  );
}

export async function deleteMcpServer(id: string, token: string, workspace?: string | null) {
  return request<void>(item(id, workspace), { method: "DELETE" }, token);
}

export async function probeMcpServer(id: string, token: string, workspace?: string | null) {
  const result = await request<{ ok: boolean }>(
    withWorkspaceQuery(`/v1/tenants/me/mcp-servers/${z.uuidv7().parse(id)}/probe`, workspace),
    { method: "POST" },
    token,
  );
  return { connected: result.ok };
}
