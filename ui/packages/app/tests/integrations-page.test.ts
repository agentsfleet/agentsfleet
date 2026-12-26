import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

const { auth, getCatalog, listMcpServers, listSecrets } = vi.hoisted(() => ({auth: vi.fn(), getCatalog: vi.fn(), listMcpServers: vi.fn(), listSecrets: vi.fn()}));
const memberships = vi.hoisted(() => vi.fn());
vi.mock("@/lib/workspace", () => ({listTenantWorkspacesCached: memberships}));
vi.mock("@/lib/api/mcp-servers", () => ({listMcpServers}));
vi.mock("@/lib/api/secrets", () => ({listSecrets}));
vi.mock("@/app/(dashboard)/settings/apps/components/McpServersSection", () => ({
  McpServersSection: (props: unknown) => React.createElement("output", null, JSON.stringify(props)),
}));
vi.mock("@clerk/nextjs/server", () => ({ auth }));
vi.mock("next/navigation", () => ({ redirect: (path: string) => { throw new Error(`redirect:${path}`); } }));
vi.mock("@/lib/api/connectors", () => ({ getConnectorCatalog: getCatalog }));
vi.mock("@/app/(dashboard)/settings/apps/components/IntegrationsConnectors", () => ({
  RetryConnectors: () => React.createElement("button", null, "Retry"),
  default: ({ catalog, unavailable }: {
    catalog: ReadonlyArray<{ id: string; connected: boolean; label: string | null }>;
    unavailable?: React.ReactNode;
  }) => React.createElement("div", {
    "data-catalog": JSON.stringify(catalog),
  }, unavailable),
}));
import Page from "@/app/(dashboard)/settings/apps/page";
import { serverRows } from "@/app/(dashboard)/settings/apps/server-rows";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";
import { ApiError } from "@/lib/api/errors";

const load = () => Page();
const CATALOG = [{ id: "jira", connected: true, label: "Support Jira" }, { id: "slack", connected: false, label: null }];
beforeEach(() => {
  vi.resetAllMocks();
  memberships.mockResolvedValue({tenant_id: "default", items: []});
  auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("session-token") });
  getCatalog.mockResolvedValue(CATALOG);
  listMcpServers.mockResolvedValue({items: []});
});

describe("organization apps loading", () => {
  it("uses one organization request for every card, status and label", async () => {
    const markup = renderToStaticMarkup((await load()).props.children[0]);
    expect(getCatalog).toHaveBeenCalledExactlyOnceWith("session-token");
    expect(markup).toContain("Support Jira");
    expect(markup).toContain("slack");
    expect(markup).not.toContain("load connectors");
  });

  it("does not report an empty app list as a load failure", async () => {
    getCatalog.mockResolvedValueOnce([]);
    expect(renderToStaticMarkup((await load()).props.children[0])).not.toContain("load connectors");
  });

  it.each([new Error("unavailable"), new ApiError("unavailable", 503, "UZ-INTERNAL-003")])("shows a retryable load failure, never invented connection data: %s", async error => {
    getCatalog.mockRejectedValueOnce(error);
    const markup = renderToStaticMarkup((await load()).props.children[0]);
    expect(markup).toContain('data-catalog="[]"');
    expect(markup).toContain(error instanceof ApiError ? "(UZ-INTERNAL-003 · 503)" : "(UZ-UNKNOWN)");
    expect(markup).toContain("Retry");
    expect(getCatalog).toHaveBeenCalledOnce();
  });

  it("does not request organization data without a session", async () => {
    auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(null) });
    await expect(load()).rejects.toThrow("redirect:/sign-in");
    expect(getCatalog).not.toHaveBeenCalled();
  });

  it.each([true, false])("composes the registry's hosted entries with the MCP list without reading secrets (available=%s)", async available => {
    const hosted = {id: "notion-mcp", mcp: {}, connected: false, label: null};
    getCatalog.mockResolvedValue([...CATALOG, hosted]);
    if (available) {
      listMcpServers.mockResolvedValue({items: [{slug: "support"}]});
    } else {
      listMcpServers.mockRejectedValue(new Error("list unavailable"));
    }
    const shell = await load();
    expect(getCatalog).toHaveBeenCalledExactlyOnceWith("session-token");
    const [apps, boundary] = shell.props.children;
    const tools = boundary.props.children;
    const markup = renderToStaticMarkup(apps) + renderToStaticMarkup(await tools.type(tools.props));
    expect(getCatalog).toHaveBeenCalledTimes(1);
    const wrapper = document.createElement("div");
    wrapper.innerHTML = markup;
    expect(JSON.parse(wrapper.querySelector("output")!.textContent!)).toEqual({hosted: [hosted],
      servers: available ? [{slug: "support"}] : null});
    expect(listSecrets).not.toHaveBeenCalled();
    expect(wrapper.querySelector("[data-catalog]")?.getAttribute("data-catalog")).toBe(JSON.stringify(CATALOG));
  });

  it("forwards valid UUIDv7 workspace_id searchParams", async () => {
    const ws2 = "0199a801-1000-7000-8000-000000000002";
    getCatalog.mockResolvedValueOnce(CATALOG);
    listMcpServers.mockResolvedValueOnce({ items: [] });
    const shell = await Page({ searchParams: Promise.resolve({ workspace_id: ` ${ws2} ` }) });
    expect(getCatalog).toHaveBeenCalledExactlyOnceWith("session-token", ws2);
    expect(listMcpServers).toHaveBeenCalledExactlyOnceWith("session-token", ws2);
    const tools = shell.props.children[1].props.children;
    expect(renderToStaticMarkup(await tools.type(tools.props))).toContain(ws2);

  });

  it.each(["", "  ", "not-a-uuid", "550e8400-e29b-41d4-a716-446655440000",
    ["0199a801-1000-7000-8000-000000000002", "0199a801-1000-7000-8000-000000000002"]].map(id => ({id})))(
    "rejects an invalid supplied workspace before either organization read ($id)", async ({id}) => {
      const shell = await Page({ searchParams: Promise.resolve({workspace_id: id}) });
      expect(renderToStaticMarkup(shell)).toContain("Invalid workspace");
      expect(getCatalog).not.toHaveBeenCalled();
      expect(listMcpServers).not.toHaveBeenCalled();
  });

  it.each(["jira", "linear", "zoho"])("shows %s while MCP servers are still loading", async provider => {
    getCatalog.mockResolvedValueOnce([{id: provider, connected: true, label: "Connected"}]);
    const delayed = Promise.withResolvers<never>();
    listMcpServers.mockReturnValueOnce(delayed.promise);
    try {
      const shell = await load();
      expect(renderToStaticMarkup(shell.props.children[0])).toContain("Connected");
      expect(listMcpServers).toHaveBeenCalledOnce();
      expect(listSecrets).not.toHaveBeenCalled();
    } finally {
      delayed.reject(new Error("unavailable"));
    }
  });
});

it("lists an app reached with a saved key once, and separately when the app takes no key", () => {
  const resource = "https://api.x.com/mcp";
  const x: ConnectorCatalogEntry = {
    id: "x-mcp", display_name: "X", description: "Search public posts", keywords: [], retired: false,
    configured: true, connected: false, label: null,
    mcp: {resource, token: {read_only: true, hint: "Uses your API quota"}},
  };
  const manual: McpServer = {
    id: "manual", slug: "x", display_name: "X", endpoint_url: resource, etag: "1",
    enabled: false, auth_kind: "bearer_secret", has_token: true, auth_header: null,
    last_probed_at: null, last_probe_error: null,
  };
  expect(serverRows([x], [manual])).toEqual([{server: manual, app: x}]);
  expect(serverRows([{...x, mcp: {resource}}], [manual])).toEqual([{app: {...x, mcp: {resource}}}, {server: manual}]);
});


it("names the organization selected by scope and isolates the editor across account changes", async () => {
  const workspace = "0199a801-1000-7000-8000-000000000002";
  memberships.mockResolvedValue({tenant_id: "home", items: [
    {id: workspace, account: {tenant_id: "shared", owner_name: "Indy"}},
    {id: "own", account: {tenant_id: "home", owner_name: "Nila"}},
  ]});
  const scoped = await Page({searchParams: Promise.resolve({workspace_id: workspace})});
  const home = await load();
  expect(scoped.props.children[0].props.organization).toBe("Indy");
  expect(scoped.props.children[1].props.children.props.organization).toBe("Indy");
  expect(home.props.children[0].props.organization).toBe("Nila");
  expect(scoped.key).not.toBe(home.key);
  memberships.mockRejectedValueOnce(new Error("owner unavailable"));
  const missing = await Page({searchParams: Promise.resolve({workspace_id: workspace})});
  expect(missing.props.children[0].props.organization).toBeUndefined();
  expect(getCatalog).toHaveBeenLastCalledWith("session-token", workspace);
});
