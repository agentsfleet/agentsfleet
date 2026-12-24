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
} from "@/app/(dashboard)/w/[workspaceId]/integrations/connector-actions";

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
  it("forwards the provider and workspace through withToken", async () => {
    disconnectConnectorMock.mockResolvedValue(undefined);

    const result = await disconnectConnectorAction("github", "ws_1");

    expect(result).toEqual({ ok: true, data: undefined });
    expect(disconnectConnectorMock).toHaveBeenCalledWith("github", "ws_1", "tok");
  });

  it("rejects a path-tampered provider before token or API work", async () => {
    const result = await disconnectConnectorAction("evil/../provider", "ws_1");

    expect(result).toEqual({ ok: false, error: "Unknown connector provider" });
    expect(withTokenMock).not.toHaveBeenCalled();
    expect(disconnectConnectorMock).not.toHaveBeenCalled();
  });

});
afterEach(() => vi.resetAllMocks());

it("limits search to the workspace and never returns identities, secrets or duplicate managed servers", async () => {
  const workspace = "0195b4ba-8d3a-7f13-8abc-b00000000001";
  expect(await serviceDestinations("../other")).toEqual([]);
  expect(withTokenMock).not.toHaveBeenCalled();
  catalog.mockResolvedValue([
    {id: "slack", display_name: "Slack", label: "Private channel"},
    {id: "managed-mcp", mcp: {}, connected: true, display_name: "Managed"},
    {id: "new-mcp", mcp: {}, display_name: "Unconfigured"},
  ]);
  servers.mockResolvedValue({items: [
    {id: "a", display_name: "Datadog", enabled: false, slug: "datadog", secret_name: "private"},
    {id: "b", display_name: "Managed", enabled: true, slug: "managed-mcp", secret_name: "managed-mcp"},
  ]});
  expect(await serviceDestinations(workspace)).toEqual([
    {id: "app-slack", name: "Slack", detail: "App"},
    {id: "server-b", name: "Managed", detail: "MCP server"},
    {id: "app-new-mcp", name: "Unconfigured", detail: "Hosted MCP server"},
    {id: "server-a", name: "Datadog", detail: "Disabled server"},
  ]);
  expect(catalog).toHaveBeenCalledWith(workspace, "tok");
  expect(servers).toHaveBeenCalledWith(workspace, "tok");
  servers.mockRejectedValueOnce(new Error("no access"));
  expect(await serviceDestinations(workspace)).toEqual([]);
});
