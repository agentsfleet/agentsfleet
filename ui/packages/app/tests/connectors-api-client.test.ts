import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Pure API-client tests for lib/api/connectors — exercise the real client against
// a stubbed fetch (no module mocks), so the provider path builder and both
// provider-parameterised calls are covered end to end. The action wrapper and the
// connect UI are proven in connector-actions / integrations-connectors; here we
// pin the wire: method, bearer, and the exact /v1/tenants/me/connectors/{provider}
// route for each provider.
const fetchMock = vi.fn();
vi.stubGlobal("fetch", fetchMock);

beforeEach(() => {
  vi.clearAllMocks();
});
afterEach(() => {
  fetchMock.mockReset();
});

describe("lib/api/connectors", () => {

  it("startConnect('github', …) POSTs to the /connect sub-path and returns the install URL", async () => {
    const install_url = "https://github.com/apps/agentsfleet/installations/new?state=signed";
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      json: async () => ({ install_url }),
    });
    const mod = await import("../lib/api/connectors");
    const res = await mod.startConnect("github", "tkn", { workspaceId: "0199a801-1000-7000-8000-000000000001" });
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/tenants/me/connectors/github/connect?workspace_id=0199a801-1000-7000-8000-000000000001"),
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ Authorization: "Bearer tkn" }),
      }),
    );
    expect(res.install_url).toBe(install_url);
  });


  it("startConnect('slack', …) POSTs to the /connect sub-path without workspace_id when omitted", async () => {
    const install_url = "https://slack.com/oauth/v2/authorize?state=signed";
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      json: async () => ({ install_url }),
    });
    const mod = await import("../lib/api/connectors");
    const res = await mod.startConnect("slack", "tkn");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/tenants/me/connectors/slack/connect"),
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ Authorization: "Bearer tkn" }),
      }),
    );
    expect(res.install_url).toBe(install_url);
  });

  it("disconnectConnector(…) DELETEs the exact provider path", async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 204 });
    const mod = await import("../lib/api/connectors");

    await mod.disconnectConnector("github", "tkn", "0199a801-1000-7000-8000-000000000001");

    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/tenants/me/connectors/github?workspace_id=0199a801-1000-7000-8000-000000000001"),
      expect.objectContaining({
        method: "DELETE",
        headers: expect.objectContaining({ Authorization: "Bearer tkn" }),
      }),
    );
  });

  it("getConnectorCatalog(…) GETs the organization /connectors collection and returns the entries", async () => {
    const entries = [
      { id: "slack", display_name: "Slack", description: "Answer messages", keywords: ["chat"], retired: false, configured: true, connected: true, label: "Support" },
      { id: "github", display_name: "GitHub", description: "Review code", keywords: [], retired: false, configured: true, connected: false, label: null },
    ];
    fetchMock.mockResolvedValue({ ok: true, status: 200, json: async () => entries });
    const mod = await import("../lib/api/connectors");
    const res = await mod.getConnectorCatalog("tkn", "0199a801-1000-7000-8000-000000000001");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/tenants/me/connectors?workspace_id=0199a801-1000-7000-8000-000000000001"),
      expect.objectContaining({
        method: "GET",
        headers: expect.objectContaining({ Authorization: "Bearer tkn" }),
      }),
    );
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(res[0]).toMatchObject({ label: "Support", description: "Answer messages", keywords: ["chat"], retired: false });
    expect(res).toHaveLength(2);
  });
  it.each([
    ["https://mcp.notion.com/mcp", true],
    ["http://mcp.notion.com/mcp", false],
    ["not a URL", false],
  ])("checks hosted MCP resource %s before rendering", async (resource, valid) => {
    const entry = {
      id: "notion-mcp", display_name: "Notion", description: "Search and edit pages", keywords: [],
      retired: false, configured: true, connected: false, label: null, mcp: {resource, token: null},
    };
    fetchMock.mockResolvedValue({ok: true, status: 200, json: async () => [entry]});
    const {getConnectorCatalog} = await import("../lib/api/connectors");
    const result = getConnectorCatalog("tkn");
    if (valid) await expect(result).resolves.toEqual([entry]);
    else await expect(result).rejects.toThrow();
  });

  it.each(["description", "keywords", "retired"])("refuses an app whose own %s is missing", async field => {
    const {[field]: moved, ...entry} = {
      id: "notion-mcp", display_name: "Notion", description: "Search and edit pages", keywords: [],
      retired: false, configured: true, connected: false, label: null,
    } as Record<string, unknown>;
    fetchMock.mockResolvedValue({ok: true, status: 200, json: async () => [{...entry, mcp: {resource: "https://mcp.notion.com/mcp", [field]: moved}}]});
    const {getConnectorCatalog} = await import("../lib/api/connectors");
    await expect(getConnectorCatalog("tkn")).rejects.toMatchObject({issues: [{path: [0, field]}]});
  });
});

it("rejects malformed workspace hints before any API request", async () => {
  const mod = await import("../lib/api/connectors");
  await expect(mod.disconnectConnector("github", "session", " ")).rejects.toThrow("Invalid workspace");
  await expect(mod.getConnectorCatalog("session", "bad")).rejects.toThrow("Invalid workspace");
  await expect(mod.startConnect("github", "session", {workspaceId: ""})).rejects.toThrow("Invalid workspace");
  expect(fetchMock).not.toHaveBeenCalled();
});
