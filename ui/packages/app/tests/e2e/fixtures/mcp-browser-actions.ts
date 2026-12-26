import type { ActionResult } from "@/lib/actions/with-token";
import type { McpCreateInput, McpPatchInput } from "@/app/(dashboard)/settings/apps/mcp-actions";
import type { McpServer } from "@/lib/api/mcp-servers";

export const sampleMcpServer: McpServer = {
  id: "0199a801-1000-7000-8000-000000000015", etag: '"3"', display_name: "Support tools",
  slug: "support-tools", endpoint_url: "https://mcp.example.test/support",
  auth_kind: "none", has_token: false, auth_header: null, enabled: false,
  last_probed_at: null, last_probe_error: null,
};

function mapCredential<T extends { credential?: string | null }>(data: T) {
  const { credential, ...rest } = data;
  return credential === undefined ? rest : { ...rest, token: credential };
}

/** Only the local component fixture receives these action requests. Playwright supplies their responses. */
async function action<T>(workspace: string | undefined, path: string, method: string, body?: unknown, etag?: string): Promise<ActionResult<T>> {
  const scope = workspace ?? "org";
  const response = await fetch(`/fixture/mcp/${scope}${path}`, {
    method, body: body === undefined ? undefined : JSON.stringify(body),
    headers: {"content-type": "application/json", ...(etag && {"if-match": etag})},
  });
  return response.json();
}
export function addMcpServer(data: McpCreateInput, workspace?: string) {
  return action<McpServer>(workspace, "", "POST", mapCredential(data));
}
export function editMcpServer(id: string, etag: string, patch: McpPatchInput, workspace?: string) {
  const mapped = "credential" in patch ? mapCredential(patch) : patch;
  return action<McpServer>(workspace, `/${id}`, "PATCH", mapped, etag);
}
export function removeMcpServer(id: string, workspace?: string) {
  return action<void>(workspace, `/${id}`, "DELETE");
}
export function testMcpServer(id: string, workspace?: string) {
  return action<{connected: boolean}>(workspace, `/${id}/probe`, "POST");
}
