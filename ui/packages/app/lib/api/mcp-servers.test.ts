import { beforeEach, expect, it, vi } from "vitest";
import { request } from "./client";
import {
  createMcpServer,
  deleteMcpServer,
  listMcpServers,
  patchMcpServer,
  probeMcpServer,
  sameMcpDestination,
} from "./mcp-servers";

vi.mock("./client", () => ({request: vi.fn()}));
const workspace = "0199a801-1000-7000-8000-000000000001";
const id = "0199a801-1000-7000-8000-000000000002";
const base = "/v1/tenants/me/mcp-servers";
const path = `${base}/${id}`;
const scopedPath = `${path}?workspace_id=${workspace}`;
beforeEach(() => vi.resetAllMocks());

it("sends the row tag for updates and uses the unconditioned delete route", async () => {
  await patchMcpServer(id, '"3"', {enabled: false}, "session", workspace);
  expect(request).toHaveBeenCalledWith(scopedPath, {method: "PATCH", headers: {"If-Match": '"3"'}, body: '{"enabled":false}'}, "session");
  await patchMcpServer(id, '"4"', {
    display_name: "Docs",
    endpoint_url: "https://example.test/mcp",
    auth_kind: "header_secret",
    auth_header: "X-Api-Key",
    enabled: true,
  }, "session");
  await patchMcpServer(id, '"5"', {
    display_name: "Docs",
    endpoint_url: "https://example.test/mcp",
    auth_kind: "none",
    token: null,
    auth_header: null,
    enabled: true,
  }, "session");
  await expect(patchMcpServer(id, '"6"', {
    display_name: "Docs",
    endpoint_url: "https://example.test/mcp",
    auth_kind: "none",
    token: "forbidden",
    auth_header: null,
    enabled: true,
  }, "session")).rejects.toThrow();
  await deleteMcpServer(id, "session");
  expect(request).toHaveBeenCalledWith(path, {method: "DELETE"}, "session");
});

it("returns only the connection outcome from a probe", async () => {
  vi.mocked(request).mockResolvedValue({ok: true, tools: [{name: "search"}], latency_ms: 42});
  await expect(probeMcpServer(id, "session")).resolves.toEqual({connected: true});
  expect(request).toHaveBeenCalledWith(`${path}/probe`, {method: "POST"}, "session");
});

it("rejects invalid credential combinations before sending a create", async () => {
  await expect(createMcpServer({slug: "test", display_name: "Test", endpoint_url: "https://example.test/mcp",
    enabled: true, auth_kind: "none", token: "secret-val", auth_header: null}, "session")).rejects.toThrow();
  await expect(createMcpServer({slug: "test", display_name: "Test", endpoint_url: "https://example.test/mcp",
    enabled: true, auth_kind: "bearer_secret", token: "", auth_header: null}, "session")).rejects.toThrow();
  expect(request).not.toHaveBeenCalled();
});

it("creates and lists organization servers with inline write-only tokens", async () => {
  await listMcpServers("session", workspace);
  expect(request).toHaveBeenCalledWith(`${base}?workspace_id=${workspace}`, {method: "GET"}, "session");
  const data = {slug: "docs", display_name: "Docs", endpoint_url: "https://example.test/mcp", auth_kind: "header_secret" as const,
    token: "docs-secret-value", auth_header: "X-API-Key", enabled: true};
  await createMcpServer(data, "session");
  const sent = vi.mocked(request).mock.calls.at(-1)?.[1]?.body;
  if (typeof sent !== "string") throw new Error("Expected a JSON request body");
  expect(JSON.parse(sent)).toEqual(data);
  const long = {...data, slug: "s".repeat(33), display_name: "n".repeat(129), endpoint_url: `https://example.test/${"p".repeat(3_000)}`};
  await createMcpServer(long, "session");
  expect(vi.mocked(request).mock.calls.at(-1)?.[1]?.body).toBe(JSON.stringify({display_name: long.display_name, endpoint_url: long.endpoint_url,
    auth_kind: "header_secret", token: "docs-secret-value", auth_header: "X-API-Key", enabled: true, slug: long.slug}));
  await expect(createMcpServer({...data, endpoint_url: "https://me:pw@example.test/"}, "session")).rejects.toThrow();
  await expect(createMcpServer({...data, endpoint_url: "https://:pw@example.test/"}, "session")).rejects.toThrow();
});

it("normalizes HTTPS endpoints and compares credential destinations case-insensitively on header name", () => {
  const saved = {endpoint_url: "https://api.example.com:443/mcp", auth_kind: "header_secret" as const, auth_header: "X-Api-Key"};
  expect(sameMcpDestination(saved, "https://API.EXAMPLE.COM/mcp", "header_secret", "x-api-key")).toBe(true);
  expect(sameMcpDestination(saved, "https://other.example.com/mcp", "header_secret", "X-Api-Key")).toBe(false);
  expect(sameMcpDestination(saved, "https://api.example.com/mcp", "bearer_secret", null)).toBe(false);
  expect(sameMcpDestination(saved, "https://api.example.com/mcp", "header_secret", "X-Other-Key")).toBe(false);
  expect(sameMcpDestination(saved, "http://api.example.com/mcp", "header_secret", "X-Api-Key")).toBe(false);
  expect(sameMcpDestination(saved, "not-a-url", "header_secret", "X-Api-Key")).toBe(false);
  expect(sameMcpDestination(null, "https://api.example.com/mcp", "header_secret", "X-Api-Key")).toBe(false);
  expect(sameMcpDestination({endpoint_url: "https://api.example.com/mcp", auth_kind: "bearer_secret", auth_header: null}, "https://api.example.com/mcp", "bearer_secret", null)).toBe(true);
  expect(sameMcpDestination({endpoint_url: "https://api.example.com/mcp", auth_kind: "header_secret", auth_header: null}, "https://api.example.com/mcp", "header_secret", null)).toBe(true);
});
