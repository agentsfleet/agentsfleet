import { expect, it, vi } from "vitest";
import { addMcpServer, editMcpServer, removeMcpServer, testMcpServer } from "@/app/(dashboard)/settings/apps/mcp-actions";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer } from "@/lib/api/mcp-servers";

vi.mock("@/lib/auth/credential", () => ({credential: async () => "session"}));
vi.mock("@/lib/api/mcp-servers", () => ({
  createMcpServer: vi.fn(), deleteMcpServer: vi.fn(), patchMcpServer: vi.fn(), probeMcpServer: vi.fn(),
}));

const workspace = "0195b4ba-8d3a-7f13-8abc-b00000000001";

it("binds all organization MCP mutations to the authenticated server credential", async () => {
  const input = {slug: "demo", display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "none" as const, credential: null, auth_header: null};
  const expected = {slug: "demo", display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "none" as const, token: null, auth_header: null};
  await addMcpServer(input, workspace);
  await editMcpServer("id", '"3"', {enabled: false}, workspace);
  await editMcpServer("id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", credential: "tok-1", auth_header: null}, workspace);
  await editMcpServer("id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", auth_header: null}, workspace);
  await removeMcpServer("id", workspace);
  await testMcpServer("id", workspace);
  expect(createMcpServer).toHaveBeenCalledWith(expected, "session", workspace);
  expect(patchMcpServer).toHaveBeenNthCalledWith(1, "id", '"3"', {enabled: false}, "session", workspace);
  expect(patchMcpServer).toHaveBeenNthCalledWith(2, "id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", token: "tok-1", auth_header: null}, "session", workspace);
  expect(patchMcpServer).toHaveBeenNthCalledWith(3, "id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", auth_header: null}, "session", workspace);
  expect(deleteMcpServer).toHaveBeenCalledWith("id", "session", workspace);
  expect(probeMcpServer).toHaveBeenCalledWith("id", "session", workspace);
});

it.each(["", " ", "bad", "550e8400-e29b-41d4-a716-446655440000"])("rejects workspace %j on every MCP operation", async value => {
  vi.clearAllMocks();
  const results = await Promise.all([
    addMcpServer({slug:"tools", display_name:"Tools", endpoint_url:"https://example.test/mcp", enabled:true, auth_kind:"none", auth_header:null}, value),
    editMcpServer("id", '"3"', {enabled: false}, value),
    removeMcpServer("id", value), testMcpServer("id", value),
  ]);
  for (const result of results) expect(result).toMatchObject({ok:false, status:400});
  for (const operation of [createMcpServer, patchMcpServer, deleteMcpServer, probeMcpServer]) expect(operation).not.toHaveBeenCalled();
});
