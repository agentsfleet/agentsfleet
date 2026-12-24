import type { ActionResult } from "@/lib/actions/with-token";
import type { McpCreate, McpPatch, McpServer } from "@/lib/api/mcp-servers";

export const sampleMcpServer: McpServer = {
  id: "0199a801-1000-7000-8000-000000000015", etag: '"3"', display_name: "Support tools",
  slug: "support-tools", endpoint_url: "https://mcp.example.test/support",
  auth_kind: "none", secret_name: null, auth_header: null, enabled: false,
  last_probed_at: null, last_probe_error: null,
};

/** Only the local component fixture receives these action requests. Playwright supplies their responses. */
async function action<T>(workspace: string, path: string, method: string, body?: unknown, etag?: string): Promise<ActionResult<T>> {
  const response = await fetch(`/fixture/mcp/${workspace}${path}`, {
    method, body: body === undefined ? undefined : JSON.stringify(body),
    headers: {"content-type": "application/json", ...(etag && {"if-match": etag})},
  });
  return response.json();
}
export async function mcpSecretNames() {
  const vault = new URLSearchParams(location.search).get("vault");
  return vault === "unavailable" ? null : vault === "empty" ? [] : [{name: "SUPPORT_API_KEY", host: null}];
}
export function addMcpServer(workspace: string, data: McpCreate) {
  return action<McpServer>(workspace, "", "POST", data);
}
export function editMcpServer(workspace: string, id: string, etag: string, patch: McpPatch) {
  return action<McpServer>(workspace, `/${id}`, "PATCH", patch, etag);
}
export function removeMcpServer(workspace: string, id: string) {
  return action<void>(workspace, `/${id}`, "DELETE");
}
export function testMcpServer(workspace: string, id: string) {
  return action<{connected: boolean}>(workspace, `/${id}/probe`, "POST");
}
