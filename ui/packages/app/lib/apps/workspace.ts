const WORKSPACE_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;

export const invalidWorkspace = {ok: false, status: 400, error: "Invalid workspace. Open Apps & tools from your workspace."} as const;

// Only omission selects the default organization. Use the UUIDv7 matcher in
// direct browser requests too, without pulling the schema runtime into Apps.
export function workspaceScope(value: unknown) {
  if (value == null) return {ok: true, data: undefined, query: ""} as const;
  const id = typeof value === "string" ? value.trim() : "";
  if (!WORKSPACE_ID.test(id)) return invalidWorkspace;
  return {ok: true, data: id, query: `?workspace_id=${id}`} as const;
}

export function withWorkspaceQuery(path: string, workspace?: string | null) {
  const scope = workspaceScope(workspace);
  if (!scope.ok) throw new Error(scope.error);
  return path + scope.query;
}
