import { expect, it, vi } from "vitest";
import { addMcpServer, editMcpServer, removeMcpServer, testMcpServer } from "@/app/(dashboard)/settings/apps/mcp-actions";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer } from "@/lib/api/mcp-servers";

vi.mock("@/lib/auth/credential", () => ({credential: async () => "session"}));
vi.mock("@/lib/api/mcp-servers", () => ({
  createMcpServer: vi.fn(), deleteMcpServer: vi.fn(), patchMcpServer: vi.fn(), probeMcpServer: vi.fn(),
}));

it("binds all organization MCP mutations to the authenticated server credential", async () => {
  const input = {slug: "demo", display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "none" as const, credential: null, auth_header: null};
  const expected = {slug: "demo", display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "none" as const, token: null, auth_header: null};
  await addMcpServer(input, "ws");
  await editMcpServer("id", '"3"', {enabled: false}, "ws");
  await editMcpServer("id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", credential: "tok-1", auth_header: null}, "ws");
  await editMcpServer("id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", auth_header: null}, "ws");
  await removeMcpServer("id", "ws");
  await testMcpServer("id", "ws");
  expect(createMcpServer).toHaveBeenCalledWith(expected, "session", "ws");
  expect(patchMcpServer).toHaveBeenNthCalledWith(1, "id", '"3"', {enabled: false}, "session", "ws");
  expect(patchMcpServer).toHaveBeenNthCalledWith(2, "id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", token: "tok-1", auth_header: null}, "session", "ws");
  expect(patchMcpServer).toHaveBeenNthCalledWith(3, "id", '"3"', {display_name: "Demo", endpoint_url: "https://example.test/mcp", enabled: true, auth_kind: "bearer_secret", auth_header: null}, "session", "ws");
  expect(deleteMcpServer).toHaveBeenCalledWith("id", "session", "ws");
  expect(probeMcpServer).toHaveBeenCalledWith("id", "session", "ws");
});
