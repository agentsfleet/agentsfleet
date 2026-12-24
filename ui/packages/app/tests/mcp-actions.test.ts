import { expect, it, vi } from "vitest";
import { listSecrets } from "@/lib/api/secrets";
import { mcpSecretNames, addMcpServer, editMcpServer, removeMcpServer, testMcpServer } from "@/app/(dashboard)/w/[workspaceId]/integrations/mcp-actions";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer } from "@/lib/api/mcp-servers";

vi.mock("@/lib/auth/credential", () => ({credential: async () => "session"}));
vi.mock("@/lib/api/secrets", () => ({listSecrets: vi.fn()}));
vi.mock("@/lib/api/mcp-servers", () => ({
  createMcpServer: vi.fn(), deleteMcpServer: vi.fn(), patchMcpServer: vi.fn(), probeMcpServer: vi.fn(),
}));
it("only returns eligible secret names for a validated workspace and active session", async () => {
  const workspace = "0199a801-1000-7000-8000-000000000015";
  expect(await mcpSecretNames("invalid")).toBeNull();
  expect(listSecrets).not.toHaveBeenCalled();
  vi.mocked(listSecrets).mockResolvedValueOnce({secrets: [
    {name: "TOKEN", kind: "custom_secret", created_at: "0"},
    {name: "BOUND", kind: "custom_secret", shape: "token", host: "example.com", created_at: "0"},
    {name: "LOGIN", kind: "custom_secret", shape: "basic", created_at: "0"},
    {name: "HEADERS", kind: "custom_secret", shape: "headers", created_at: "0"},
    {name: "HIDDEN", kind: "connection", created_at: "0"},
  ]}).mockRejectedValueOnce(new Error("private"));
  expect(await mcpSecretNames(workspace)).toEqual([{name: "TOKEN", host: null}, {name: "BOUND", host: "example.com"}]);
  expect(listSecrets).toHaveBeenCalledExactlyOnceWith(workspace, "session");
  expect(await mcpSecretNames(workspace)).toBeNull();
});

it("binds all mutations to the authenticated server credential", async () => {
  const data = {slug:"demo",display_name:"Demo",endpoint_url:"https://example.test/mcp",enabled:true,auth_kind:"none" as const,secret_name:null,auth_header:null};
  await addMcpServer("ws",data);
  await editMcpServer("ws","id",'"3"',{enabled:false});
  await removeMcpServer("ws","id");
  await testMcpServer("ws","id");
  expect(createMcpServer).toHaveBeenCalledWith("ws",data,"session");
  expect(patchMcpServer).toHaveBeenCalledWith("ws","id",'"3"',{enabled:false},"session");
  expect(deleteMcpServer).toHaveBeenCalledWith("ws","id","session");
  expect(probeMcpServer).toHaveBeenCalledWith("ws","id","session");
});
