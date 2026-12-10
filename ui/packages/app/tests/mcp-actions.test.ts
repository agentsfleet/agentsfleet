import { expect, it, vi } from "vitest";
import { addMcpServer, editMcpServer, removeMcpServer, testMcpServer } from "@/app/(dashboard)/w/[workspaceId]/integrations/mcp-actions";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer } from "@/lib/api/mcp-servers";

vi.mock("@/lib/actions/with-token", () => ({withToken: (call: (token: string) => unknown) => call("session")}));
vi.mock("@/lib/api/mcp-servers", () => ({
  createMcpServer: vi.fn(), deleteMcpServer: vi.fn(), patchMcpServer: vi.fn(), probeMcpServer: vi.fn(),
}));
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
