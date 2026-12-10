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
