"use server";

import { workspaceScope } from "@/lib/connectors/workspace";
import { withToken, type ActionResult } from "@/lib/actions/with-token";
import {
  createMcpServer,
  deleteMcpServer,
  patchMcpServer,
  probeMcpServer,
  type McpCreate,
  type McpPatch,
  type McpSettings,
} from "@/lib/api/mcp-servers";

export type McpCreateInput = Omit<McpCreate, "token"> & { credential?: string | null };
export type McpPatchInput =
  | (Omit<McpSettings, "token"> & { credential?: string | null })
  | { enabled: boolean; display_name?: string };

function mapCredential<T extends { credential?: string | null }>(
  data: T,
): Omit<T, "credential"> & { token?: string | null } {
  const { credential, ...rest } = data;
  return credential === undefined ? rest : { ...rest, token: credential };
}

async function withWorkspace<T>(workspace: string | null | undefined, run: (token: string, id?: string | null) => Promise<T>): Promise<ActionResult<T>> {
  const scope = workspaceScope(workspace);
  if (!scope.ok) return scope;
  return withToken(token => run(token, scope.data));
}

export async function addMcpServer(data: McpCreateInput, workspace?: string | null) {
  return withWorkspace(workspace, (token, scoped) => createMcpServer(mapCredential(data), token, scoped));
}

export async function editMcpServer(id: string, etag: string, data: McpPatchInput, workspace?: string | null) {
  const mapped: McpPatch = "endpoint_url" in data ? mapCredential(data) : data;
  return withWorkspace(workspace, (token, scoped) => patchMcpServer(id, etag, mapped, token, scoped));
}

export async function removeMcpServer(id: string, workspace?: string | null) {
  return withWorkspace(workspace, (token, scoped) => deleteMcpServer(id, token, scoped));
}

export async function testMcpServer(id: string, workspace?: string | null) {
  return withWorkspace(workspace, (token, scoped) => probeMcpServer(id, token, scoped));
}
