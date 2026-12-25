import { beforeEach, expect, it, vi } from "vitest";
import { request } from "./client";
import { createMcpServer, deleteMcpServer, patchMcpServer, probeMcpServer } from "./mcp-servers";

vi.mock("./client", () => ({request: vi.fn()}));
const workspace = "0199a801-1000-7000-8000-000000000001";
const id = "0199a801-1000-7000-8000-000000000002";
const path = `/v1/workspaces/${workspace}/mcp-servers/${id}`;
beforeEach(() => vi.resetAllMocks());

it("sends the row tag for updates and uses the unconditioned delete route", async () => {
  await patchMcpServer(workspace, id, '"3"', {enabled: false}, "session");
  expect(request).toHaveBeenCalledWith(path, {method: "PATCH", headers: {"If-Match": '"3"'}, body: '{"enabled":false}'}, "session");
  await deleteMcpServer(workspace, id, "session");
  expect(request).toHaveBeenCalledWith(path, {method: "DELETE"}, "session");
});

it("returns only the connection outcome from a probe", async () => {
  vi.mocked(request).mockResolvedValue({ok: true, tools: [{name: "search"}], latency_ms: 42});
  await expect(probeMcpServer(workspace, id, "session")).resolves.toEqual({connected: true});
});

it("rejects invalid credential combinations before sending a create", () => {
  expect(() => createMcpServer(workspace, {slug: "test", display_name: "Test", endpoint_url: "https://example.test/mcp",
    enabled: true, auth_kind: "none", secret_name: "token", auth_header: null}, "session")).toThrow();
  expect(request).not.toHaveBeenCalled();
});

it("creates and lists workspace servers with credential references", async () => {
  const {listMcpServers} = await import("./mcp-servers");
  await listMcpServers(workspace, "session");
  expect(request).toHaveBeenCalledWith(path.slice(0, path.lastIndexOf("/")), {method:"GET"}, "session");
  const data = {slug:"docs",display_name:"Docs",endpoint_url:"https://example.test/mcp",auth_kind:"header_secret" as const,
    secret_name:"docs-key",auth_header:"X-API-Key",enabled:true};
  await createMcpServer(workspace, data, "session");
  const sent = vi.mocked(request).mock.calls.at(-1)?.[1]?.body;
  if (typeof sent !== "string") throw new Error("Expected a JSON request body");
  expect(JSON.parse(sent)).toEqual(data);
  const long = {...data, slug: "s".repeat(33), display_name: "n".repeat(129), endpoint_url: `https://example.test/${"p".repeat(3_000)}`};
  await createMcpServer(workspace, long, "session");
  expect(vi.mocked(request).mock.calls.at(-1)?.[1]?.body).toBe(JSON.stringify({display_name: long.display_name, endpoint_url: long.endpoint_url,
    auth_kind: "header_secret", secret_name: "docs-key", auth_header: "X-API-Key", enabled: true, slug: long.slug}));
  expect(() => createMcpServer(workspace,{...data,endpoint_url:"https://me:pw@example.test/"}, "session")).toThrow();
  expect(() => createMcpServer(workspace,{...data,endpoint_url:"https://:pw@example.test/"}, "session")).toThrow();
});
