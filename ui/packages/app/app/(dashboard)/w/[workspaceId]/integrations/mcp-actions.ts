"use server";

import { withToken } from "@/lib/actions/with-token";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer, type McpCreate, type McpPatch } from "@/lib/api/mcp-servers";

export async function addMcpServer(workspace: string, data: McpCreate) {
  return withToken(token => createMcpServer(workspace, data, token));
}
export async function editMcpServer(workspace: string, id: string, etag: string, data: McpPatch) {
  return withToken(token => patchMcpServer(workspace, id, etag, data, token));
}
export async function removeMcpServer(workspace: string, id: string) {
  return withToken(token => deleteMcpServer(workspace, id, token));
}
export async function testMcpServer(workspace: string, id: string) {
  return withToken(token => probeMcpServer(workspace, id, token));
}
