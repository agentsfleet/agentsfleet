import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// connector-actions are thin server-action wrappers: they re-validate the provider
// id's SHAPE (untrusted wire argument), then forward through withToken to the
// connectors API client. No token or secret passes through them; the real
// connect/probe security boundary is the backend. The provider is NOT checked
// against an allowlist — that would duplicate the registry — so a newly registered
// provider connects with no change here. Mock both module boundaries.
const { catalog, servers, disconnectConnectorMock, withTokenMock } = vi.hoisted(() => ({
  catalog: vi.fn(),
  servers: vi.fn(),
  disconnectConnectorMock: vi.fn(),
  withTokenMock: vi.fn(),
}));

vi.mock("@/lib/actions/with-token", () => ({ withToken: withTokenMock }));
vi.mock("@/lib/api/mcp-servers", () => ({ listMcpServers: servers }));
vi.mock("@/lib/api/connectors", () => ({
  getConnectorCatalog: catalog,
  disconnectConnector: disconnectConnectorMock,
}));

import {
  serviceDestinations,
  disconnectConnectorAction,
} from "@/app/(dashboard)/settings/apps/connector-actions";

beforeEach(() => {
  vi.clearAllMocks();
  // Faithful to the real withToken: forward a resolved token; normalise a thrown
  // error into { ok: false } rather than letting it escape the action.
  withTokenMock.mockImplementation(async (fn: (t: string) => Promise<unknown>) => {
    try {
      return { ok: true, data: await fn("tok") };
    } catch (e) {
      return { ok: false, error: e instanceof Error ? e.message : String(e) };
    }
  });
});

describe("disconnectConnectorAction", () => {
  it("forwards the provider and optional workspace through withToken", async () => {
    const workspace = "0195b4ba-8d3a-7f13-8abc-b00000000001";
    disconnectConnectorMock.mockResolvedValue(undefined);

    const result = await disconnectConnectorAction("github", workspace);

    expect(result).toEqual({ ok: true, data: undefined });
    expect(disconnectConnectorMock).toHaveBeenCalledWith("github", "tok", workspace);

    expect(await disconnectConnectorAction("github")).toEqual({ ok: true, data: undefined });
    expect(disconnectConnectorMock).toHaveBeenLastCalledWith("github", "tok", undefined);
  });

  it("rejects a path-tampered provider before token or API work", async () => {
    const result = await disconnectConnectorAction("evil/../provider", "ws_1");

    expect(result).toEqual({ ok: false, error: "Unknown connector provider" });
    expect(withTokenMock).not.toHaveBeenCalled();
    expect(disconnectConnectorMock).not.toHaveBeenCalled();
  });

});
afterEach(() => vi.resetAllMocks());

it("scopes search to the organization and never returns identities, secrets or duplicate managed servers", async () => {
  const workspace = "0195b4ba-8d3a-7f13-8abc-b00000000001";
  expect(await serviceDestinations("../other")).toEqual([]);
  expect(withTokenMock).not.toHaveBeenCalled();
  catalog.mockResolvedValue([
    {id: "slack", display_name: "Slack", label: "Private channel"},
    {id: "managed-mcp", mcp: {}, connected: true, display_name: "Managed"},
    {id: "new-mcp", mcp: {}, display_name: "Unconfigured"},
  ]);
  servers.mockResolvedValue({items: [
    {id: "a", display_name: "Datadog", enabled: false, slug: "datadog", has_token: true},
    {id: "b", display_name: "Managed", enabled: true, slug: "managed-mcp", has_token: true},
  ]});
  expect(await serviceDestinations(workspace)).toEqual([
    {id: "app-slack", name: "Slack", detail: "App"},
    {id: "server-b", name: "Managed", detail: "MCP server"},
    {id: "app-new-mcp", name: "Unconfigured", detail: "Hosted MCP server"},
    {id: "server-a", name: "Datadog", detail: "Disabled server"},
  ]);
  expect(catalog).toHaveBeenCalledWith("tok", workspace);
  expect(servers).toHaveBeenCalledWith("tok", workspace);
  servers.mockRejectedValueOnce(new Error("no access"));
  expect(await serviceDestinations(workspace)).toEqual([]);
  catalog.mockResolvedValueOnce([]);
  servers.mockResolvedValueOnce({items: []});
  expect(await serviceDestinations()).toEqual([]);
  expect(catalog).toHaveBeenLastCalledWith("tok", undefined);
});

it.each(["", "  ", "malformed", "550e8400-e29b-41d4-a716-446655440000"])("never falls back to another organization for %j", async invalid => {
  expect(await disconnectConnectorAction("github", invalid)).toMatchObject({ok:false, status:400});
  expect(await serviceDestinations(invalid)).toEqual([]);
  expect(withTokenMock).not.toHaveBeenCalled();
  expect(disconnectConnectorMock).not.toHaveBeenCalled();
});
