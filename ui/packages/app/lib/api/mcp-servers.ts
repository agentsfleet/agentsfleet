import { z } from "zod";
import { request } from "./client";

const endpoint = z.url({ protocol: /^https$/ }).max(2048).refine(value => {
  const url = new URL(value);
  return !url.username && !url.password;
}, "Use a public HTTPS URL without credentials.");
const fields = z.object({
  display_name: z.string().trim().min(1).max(128),
  endpoint_url: endpoint,
  auth_kind: z.enum(["none", "bearer_secret", "header_secret"]),
  secret_name: z.string().trim().min(1).nullable(),
  auth_header: z.string().trim().min(1).nullable(),
  enabled: z.boolean(),
});
const credentialsMatch = (value: z.infer<typeof fields>) =>
  (value.auth_kind !== "none") === (value.secret_name !== null) &&
  (value.auth_kind === "header_secret") === (value.auth_header !== null);

export const createMcpSchema = fields.extend({slug: z.string().regex(/^[a-z0-9-]{1,32}$/)}).strict().refine(credentialsMatch);
export const patchMcpSchema = z.union([fields.strict().refine(credentialsMatch), fields.pick({enabled: true}).extend({display_name: fields.shape.display_name.optional()}).strict()]);
export type McpSettings = z.infer<typeof fields>;
export type McpCreate = z.infer<typeof createMcpSchema>;
export type McpPatch = z.infer<typeof patchMcpSchema>;
export type McpServer = McpCreate & {
  id: string; etag: string; last_probed_at: string | null; last_probe_error: string | null;
};

function collection(workspace: string) {
  return `/v1/workspaces/${z.uuid().parse(workspace)}/mcp-servers`;
}
function item(workspace: string, id: string) {
  return `${collection(workspace)}/${z.uuid().parse(id)}`;
}
export function listMcpServers(workspace: string, token: string) {
  return request<{items: McpServer[]}>(collection(workspace), {method: "GET"}, token);
}
export function createMcpServer(workspace: string, data: McpCreate, token: string) {
  return request<McpServer>(collection(workspace), {method: "POST", body: JSON.stringify(createMcpSchema.parse(data))}, token);
}
export function patchMcpServer(workspace: string, id: string, etag: string, data: McpPatch, token: string) {
  return request<McpServer>(item(workspace, id), {method: "PATCH", headers: {"If-Match": z.string().regex(/^"\d+"$/).parse(etag)},
    body: JSON.stringify(patchMcpSchema.parse(data))}, token);
}
export function deleteMcpServer(workspace: string, id: string, token: string) {
  return request<void>(item(workspace, id), {method: "DELETE"}, token);
}
export async function probeMcpServer(workspace: string, id: string, token: string) {
  const result = await request<{ok: boolean}>(`${item(workspace, id)}/probe`, {method: "POST"}, token);
  return {connected: result.ok};
}
