import type { z } from "zod";
import type { MemoryAccess, MemoryEntry } from "../types";
import { MemoryAccessSchema, MemoryPageSchema } from "./memory-schemas";
import { request } from "./client";
import { QUERY_STARTING_AFTER } from "./paging";

export type { MemoryAccess, MemoryEntry };

// The tenant memory surface — the console's dashboard caller of the memory
// read (the CLI also lists memories). The read is `fleet:read` and pages by
// keyset (`starting_after` → `next_cursor`, newest-created first); the forget
// is `fleet:write`.

export type MemoryListResponse = z.infer<typeof MemoryPageSchema>;

// GET …/fleets/{id}/memories — one page of what the fleet knows, as long as the server makes it.
// `content` is the entry body (the column name is `content`, not `text`).
export async function listMemories(
  workspaceId: string,
  fleetId: string,
  token: string,
  startingAfter: string | null = null,
): Promise<MemoryListResponse> {
  const q = startingAfter === null ? "" : `?${new URLSearchParams({ [QUERY_STARTING_AFTER]: startingAfter })}`;
  return MemoryPageSchema.parse(await request<unknown>(
    `/v1/workspaces/${workspaceId}/fleets/${fleetId}/memories${q}`,
    { method: "GET" },
    token,
  ));
}

// DELETE …/fleets/{id}/memories/{key} — the operator's correction path when a
// fleet learned something wrong. 204 on success; a missing key throws an
// ApiError with status 404 (UZ-MEM-004) — a mistyped key is surfaced, not
// swallowed. The key is path-encoded.
export async function forgetMemory(
  workspaceId: string,
  fleetId: string,
  key: string,
  token: string,
): Promise<void> {
  await request<void>(
    `/v1/workspaces/${workspaceId}/fleets/${fleetId}/memories/${encodeURIComponent(key)}`,
    { method: "DELETE" },
    token,
  );
}

// PATCH …/fleets/{id}/memory-access — the fleet's two shared-memory grants,
// under `fleet:write`. A grant the change leaves out keeps its value; the reply
// is both grants as they now stand.
export async function setMemoryAccess(
  workspaceId: string,
  fleetId: string,
  change: Partial<MemoryAccess>,
  token: string,
): Promise<MemoryAccess> {
  return MemoryAccessSchema.parse(await request<unknown>(
    `/v1/workspaces/${workspaceId}/fleets/${fleetId}/memory-access`,
    { method: "PATCH", body: JSON.stringify(change) },
    token,
  ));
}
