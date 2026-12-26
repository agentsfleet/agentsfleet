"use server";

import { withToken } from "@/lib/actions/with-token";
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

export async function addMcpServer(data: McpCreateInput, workspace?: string | null) {
  return withToken(token => createMcpServer(mapCredential(data), token, workspace));
}

export async function editMcpServer(id: string, etag: string, data: McpPatchInput, workspace?: string | null) {
  const mapped: McpPatch = "endpoint_url" in data ? mapCredential(data) : data;
  return withToken(token => patchMcpServer(id, etag, mapped, token, workspace));
}

export async function removeMcpServer(id: string, workspace?: string | null) {
  return withToken(token => deleteMcpServer(id, token, workspace));
}

export async function testMcpServer(id: string, workspace?: string | null) {
  return withToken(token => probeMcpServer(id, token, workspace));
}
