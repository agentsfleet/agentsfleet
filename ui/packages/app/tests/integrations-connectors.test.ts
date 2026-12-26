import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { routerRefresh, routerReplace } from "./helpers/dashboard-mocks";

// The connectors card grid is registry-driven: it renders whatever the catalog
// returns (`ConnectorCatalogEntry[]`), so these tests feed a catalog and assert
// the cards mirror it — no provider list is baked into the component. All
// connectors are OAuth/app_install (api-key providers are custom secrets, not
// connectors). The connect action is mocked; the real security boundary is the
// backend, proven by its own suite.
const { disconnectConnectorActionMock, captureProductEventMock } = vi.hoisted(() => ({
  disconnectConnectorActionMock: vi.fn(),
  captureProductEventMock: vi.fn(),
}));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: captureProductEventMock }));
vi.mock("next/navigation", async () => (await import("./helpers/dashboard-mocks")).nextNavigationMock());
vi.mock("@/app/(dashboard)/settings/apps/connector-actions", () => ({
  disconnectConnectorAction: disconnectConnectorActionMock,
}));
import ConnectedAppsLayout from "@/app/(dashboard)/settings/apps/layout";
import IntegrationsConnectors from "@/app/(dashboard)/settings/apps/components/IntegrationsConnectors";
import { ConnectorsUnavailable } from "@/app/(dashboard)/settings/apps/components/ConnectorsUnavailable";
import { type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { EVENTS } from "@/lib/analytics/events";

const WS = "0199a801-1000-7000-8000-000000000001";
const PAGE_SHOW_EVENT = "pageshow";

function entry(
  over: Partial<ConnectorCatalogEntry> & Pick<ConnectorCatalogEntry, "id">,
): ConnectorCatalogEntry {
  return { display_name: over.id, description: "Does its work", keywords: [], retired: false, configured: true, connected: false, label: null, ...over };
}

const GITHUB = entry({ id: "github", display_name: "GitHub" });
const SLACK = entry({ id: "slack", display_name: "Slack" });
const ZOHO = entry({ id: "zoho", display_name: "Zoho Desk" });

function renderConnectors(catalog: ConnectorCatalogEntry[]) {
  return render(React.createElement(IntegrationsConnectors, { workspaceId: WS, catalog }));
}

function stubWindowLocation() {
  const original = window.location;
  const assigned: string[] = [];
  Object.defineProperty(window, "location", {
    configurable: true,
    value: {
      ...original,
      assign(v: string) {
        assigned.push(v);
      },
      get href() {
        return assigned.at(-1) ?? "";
      },
    },
  });
  return {
    assigned,
    restore: () => Object.defineProperty(window, "location", { configurable: true, value: original }),
  };
}

afterEach(() => {
  cleanup();
  disconnectConnectorActionMock.mockReset();
  routerRefresh.mockReset();
  routerReplace.mockReset();
  captureProductEventMock.mockReset();
});

describe("IntegrationsConnectors (test_ui_connectors_cards_from_catalog)", () => {
  it.each([
    {
      label: "surfaces fetch error code and HTTP status when captured (test_connector_fetch_error_logged)",
      catalogError: { code: "UZ-INTERNAL-003", status: 500 },
      include: ["Couldn't load connectors", "UZ-INTERNAL-003", "500"],
      exclude: [],
    },
    {
      label: "omits status segment when failure has no HTTP status",
      catalogError: { code: "UZ-UNKNOWN", status: null },
      include: ["(UZ-UNKNOWN)"],
      exclude: ["·"],
    },
  ])("error state: $label", ({ catalogError, include, exclude }) => {
    render(React.createElement(IntegrationsConnectors, {
      workspaceId: WS, catalog: [], unavailable: React.createElement(ConnectorsUnavailable, { error: catalogError }),
    }));
    const empty = screen.getByTestId("connectors-empty");
    expect(screen.queryByText("No matching apps")).toBeNull();
    expect(screen.queryByTestId("integration-github")).toBeNull();
    for (const text of include) expect(empty.textContent).toContain(text);
    for (const forbidden of exclude) expect(empty.textContent).not.toContain(forbidden);
  });

  it.each([
    {
      label: "offers Disconnect for an existing connection even when unconfigured",
      catalog: [{ ...SLACK, connected: true, configured: false }],
      assert: () => {
        expect(screen.getByRole("button", { name: "Disconnect Slack" }).hasAttribute("disabled")).toBe(false);
        expect(screen.queryByRole("button", { name: "Request access to Slack" })).toBeNull();
      },
    },
    {
      label: "renders one card per catalog entry without hard-coded providers",
      catalog: [GITHUB, SLACK, ZOHO],
      assert: () => {
        for (const e of [GITHUB, SLACK, ZOHO]) {
          expect(screen.getByTestId(`integration-${e.id}`).textContent).toContain(e.display_name);
        }
        expect(screen.queryByTestId("integration-jira")).toBeNull();
      },
    },
    {
      label: "renders a provider with no bespoke icon via generic fallback",
      catalog: [entry({ id: "webhooks_custom", display_name: "Custom" })],
      assert: () => {
        expect(screen.getByTestId("integration-webhooks_custom").textContent).toContain("Custom");
      },
    },
    {
      label: "renders not-connected OAuth row with neutral text and Connect button",
      catalog: [GITHUB],
      assert: () => {
        const github = screen.getByTestId("integration-github");
        expect(github.textContent).toContain("Not connected");
        expect(github.textContent).not.toContain("GITHUB_TOKEN");
        expect(screen.getByRole("button", { name: "Connect GitHub" })).toBeTruthy();
        expect(within(github).getByText("Not connected").tagName).toBe("P");
      },
    },
    {
      label: "offers Disconnect directly on a connected GitHub row",
      catalog: [{ ...GITHUB, connected: true }],
      assert: () => {
        const row = within(screen.getByTestId("integration-github"));
        expect(row.getByText("Connected")).toBeTruthy();
        expect(row.getByRole("button", { name: "Disconnect GitHub" })).toBeTruthy();
        expect(screen.queryByRole("dialog")).toBeNull();
      },
    },
    {
      label: "derives connected status for Zoho Desk",
      catalog: [{ ...ZOHO, connected: true }],
      assert: () => {
        expect(within(screen.getByTestId("integration-zoho")).getByText("Connected")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Disconnect Zoho Desk" })).toBeTruthy();
      },
    },
    {
      label: "gives identical visible actions provider-specific accessible names",
      catalog: [GITHUB, SLACK],
      assert: () => {
        expect(screen.getByRole("button", { name: "Connect GitHub" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Connect Slack" })).toBeTruthy();
      },
    },
    {
      label: "shows Slack team identity and two-way sync hint",
      catalog: [{ ...SLACK, connected: true, label: "Acme Corp" }],
      assert: () => {
        const row = within(screen.getByTestId("integration-slack"));
        expect(row.getByText("Connected · Acme Corp")).toBeTruthy();
        expect(
          row.getByText("Two-way sync active: mention the app in public or private channels, or send it a direct message."),
        ).toBeTruthy();
      },
    },
    {
      label: "shows full catalog together without a search filter",
      catalog: [GITHUB, { ...SLACK, connected: true, label: "Release team" }],
      assert: () => {
        expect(screen.getByRole("button", { name: "Connect GitHub" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Disconnect Slack" })).toBeTruthy();
        expect(screen.getByText("Connected · Release team")).toBeTruthy();
        expect(screen.queryByRole("searchbox")).toBeNull();
      },
    },
  ])("static card render: $label", ({ catalog, assert }) => {
    renderConnectors(catalog);
    assert();
  });

  it("should say it is disconnecting, and refuse a second click, while the write is in flight", async () => {
    let release: (value: unknown) => void = () => {};
    disconnectConnectorActionMock.mockReturnValue(
      new Promise((resolve) => {
        release = resolve;
      }),
    );
    renderConnectors([{ ...GITHUB, connected: true }]);

    fireEvent.click(screen.getByRole("button", { name: "Disconnect GitHub" }));

    const busy = await screen.findByRole("button", { name: "Disconnecting…" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(busy.getAttribute("aria-busy")).toBe("true");
    expect(busy.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(busy);
    expect(disconnectConnectorActionMock).toHaveBeenCalledTimes(1);

    release({ ok: true });
    await waitFor(() => expect(routerRefresh).toHaveBeenCalled());
  });

  it("should say it is connecting with a spinner and navigate directly to the start route", async () => {
    const loc = stubWindowLocation();
    try {
      renderConnectors([ZOHO]);

      fireEvent.click(screen.getByRole("button", { name: "Connect Zoho Desk" }));

      const busy = await screen.findByRole("button", { name: "Connecting…" });
      expect(busy.getAttribute("aria-busy")).toBe("true");
      expect((busy as HTMLButtonElement).disabled).toBe(true);
      expect(loc.assigned).toEqual([`/api/connectors/zoho/start?workspace_id=${WS}`]);
      fireEvent(window, new Event("focus"));
      expect(await screen.findByRole("button", { name: "Connect Zoho Desk" })).toBeTruthy();
    } finally {
      loc.restore();
    }
  });

  it("redirects once to the direct start route and lets a restored page start a fresh connection", async () => {
    const loc = stubWindowLocation();
    try {
      renderConnectors([GITHUB]);
      fireEvent.click(screen.getByRole("button", { name: "Connect GitHub" }));
      expect(loc.assigned).toEqual([`/api/connectors/github/start?workspace_id=${WS}`]);
      const busy = screen.getByRole("button", { name: "Connecting…" });
      fireEvent(window, new Event(PAGE_SHOW_EVENT));
      expect((busy as HTMLButtonElement).disabled).toBe(true);
      const restored = new Event(PAGE_SHOW_EVENT);
      Object.defineProperty(restored, "persisted", { value: true });
      fireEvent(window, restored);
      fireEvent.click(screen.getByRole("button", { name: "Connect GitHub" }));
      expect(loc.assigned).toHaveLength(2);
    } finally {
      loc.restore();
    }
  });

  it("focuses the connector in the sign-in return URL when its row mounts", () => {
    const original = window.location.href;
    window.history.replaceState(null, "", "?tab=apps#app-slack");
    try {
      renderConnectors([GITHUB, {...SLACK, connected: true}]);
      expect(document.activeElement).toBe(screen.getByTestId("integration-slack"));
      expect(routerReplace).toHaveBeenCalledExactlyOnceWith(`${window.location.pathname}?tab=apps`, {scroll: false});
    } finally {
      window.history.replaceState(null, "", original);
    }
  });

  it("keeps the sign-in return destination when the row cannot take focus", () => {
    const original = window.location.href;
    const focus = vi.spyOn(HTMLElement.prototype, "focus").mockImplementationOnce(() => {});
    window.history.replaceState(null, "", "#app-slack");
    try {
      renderConnectors([{...SLACK, connected: true}]);
      expect(document.activeElement).not.toBe(screen.getByTestId("integration-slack"));
      expect(routerReplace).not.toHaveBeenCalled();
    } finally {
      focus.mockRestore();
      window.history.replaceState(null, "", original);
    }
  });

  it("disconnects from the row and shows Connect when the catalog refreshes", async () => {
    disconnectConnectorActionMock.mockResolvedValue({ ok: true, data: undefined });
    const view = renderConnectors([{ ...GITHUB, connected: true }]);

    const disconnect = screen.getByRole("button", { name: "Disconnect GitHub" });
    disconnect.focus();
    fireEvent.click(disconnect);

    await waitFor(() => expect(disconnectConnectorActionMock).toHaveBeenCalledWith("github", WS));
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    view.rerender(React.createElement(IntegrationsConnectors, { workspaceId: WS, catalog: [GITHUB] }));
    const row = within(screen.getByTestId("integration-github"));
    expect(row.getByText("Not connected")).toBeTruthy();
    expect(row.getByRole("button", { name: "Connect GitHub" })).toBe(document.activeElement);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("surfaces a Disconnect failure inline and keeps the connected row", async () => {
    disconnectConnectorActionMock.mockResolvedValue({
      ok: false,
      error: "boom",
      errorCode: "UZ-INTERNAL-003",
    });
    renderConnectors([{ ...GITHUB, connected: true }]);

    fireEvent.click(screen.getByRole("button", { name: "Disconnect GitHub" }));

    const row = within(screen.getByTestId("integration-github"));
    await waitFor(() => {
      expect(row.getByRole("alert")).toBeTruthy();
      expect(row.getByRole("button", { name: "Disconnect GitHub" }).hasAttribute("aria-disabled")).toBe(false);
    });
    expect(row.getByText("Connected")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(routerRefresh).not.toHaveBeenCalled();
  });

  it.each([
    [new Error("disconnect threw"), "Couldn't disconnect GitHub. Try again, or check Activity for what blocked it."],
    ["non-error disconnect failure", "Couldn't disconnect GitHub. Try again, or check Activity for what blocked it."],
  ])("surfaces a thrown disconnect failure %#", async (cause, message) => {
    disconnectConnectorActionMock.mockRejectedValue(cause);
    renderConnectors([{ ...GITHUB, connected: true }]);

    fireEvent.click(screen.getByRole("button", { name: "Disconnect GitHub" }));

    expect(await screen.findByText(message)).toBeTruthy();
    expect(routerRefresh).not.toHaveBeenCalled();
  });

  it("requests connector access and confirms it without navigation or setup actions", () => {
    renderConnectors([entry({ id: "jira", display_name: "Jira", configured: false })]);
    const jira = screen.getByTestId("integration-jira");
    const request = within(jira).getByRole("button", { name: "Request access to Jira" });
    expect(request.textContent).toBe("Request access");
    expect(request.closest("p")).toBeNull();
    expect(jira.textContent).toContain("Requires platform setup");
    expect(jira.textContent).not.toContain("Admin setup required");
    expect(screen.queryByRole("button", { name: /connect jira/i })).toBeNull();
    expect(within(jira).queryByRole("link")).toBeNull();
    expect(captureProductEventMock).not.toHaveBeenCalled();
    expect(screen.getByTestId("workspace-toast").getAttribute("aria-hidden")).toBe("true");
    const currentUrl = window.location.href;
    fireEvent.click(request);
    expect(captureProductEventMock).toHaveBeenCalledExactlyOnceWith(EVENTS.integration_requested, {
      integration_id: "jira",
      integration_name: "Jira",
    });
    expect(screen.getByTestId("workspace-toast").textContent).toBe("Requested");
    expect(screen.getByTestId("workspace-toast").getAttribute("aria-hidden")).toBe("false");
    expect(window.location.href).toBe(currentUrl);
    expect(disconnectConnectorActionMock).not.toHaveBeenCalled();
    expect(routerRefresh).not.toHaveBeenCalled();
  });

  it("says there are no apps yet when none are published", () => {
    renderConnectors([]);
    expect(screen.getByText("No apps yet")).toBeTruthy();
    expect(screen.queryByText("No matching apps")).toBeNull();
  });

  it("offers a real retry after the connector catalogue fails", () => {
    render(React.createElement(ConnectorsUnavailable, { error: { code: "UZ-UNKNOWN", status: null } }));
    const before = routerRefresh.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(routerRefresh).toHaveBeenCalledTimes(before + 1);
  });
});

it("searches connected apps, clears the query, and focuses the MCP section", () => {
  render(React.createElement(ConnectedAppsLayout, null,
    React.createElement(IntegrationsConnectors, {workspaceId: WS, catalog: [{...GITHUB, connected: true, label: "GitHub"}, SLACK]}),
    React.createElement("section", {id: "mcp-servers", "aria-label": "MCP list", tabIndex: -1}),
  ));
  const expand = screen.getByRole("button", {name: "GitHub"});
  expect(screen.getByText("Connected")).toBeTruthy();
  expect(expand.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(expand);
  expect(expand.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByText(/Two-way sync active/)).toBeTruthy();
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, {target: {value: "nowhere"}});
  expect(screen.getByText("No matching apps")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Clear search"}));
  expect(document.activeElement).toBe(search);
  const mcp = screen.getByRole("region", {name: "MCP list"});
  const scroll = vi.fn();
  mcp.scrollIntoView = scroll;
  fireEvent.click(screen.getByRole("button", {name: "MCP servers"}));
  expect(document.activeElement).toBe(mcp);
  expect(scroll).toHaveBeenCalledExactlyOnceWith({block: "start"});
  mcp.id = "mcp-list-unavailable";
  fireEvent.click(screen.getByRole("button", {name: "MCP servers"}));
  expect(scroll).toHaveBeenCalledOnce();
});

it("starts and disconnects organization apps without a workspace query parameter", async () => {
  const location = stubWindowLocation();
  disconnectConnectorActionMock.mockResolvedValue({ ok: true, data: undefined });
  try {
    render(React.createElement(IntegrationsConnectors, {
      catalog: [SLACK, { ...GITHUB, connected: true, label: "acme" }],
    }));
    fireEvent.click(screen.getByRole("button", { name: "Connect Slack" }));
    expect(location.assigned).toEqual(["/api/connectors/slack/start"]);
    fireEvent.click(screen.getByRole("button", { name: "GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Disconnect GitHub" }));
    await waitFor(() => expect(disconnectConnectorActionMock).toHaveBeenCalledWith("github", undefined));
  } finally {
    location.restore();
  }
});

it("identifies which organization loses app access", () => {
  render(React.createElement(IntegrationsConnectors, {
    workspaceId: WS, organization: "Indy", catalog: [{...GITHUB, connected: true}],
  }));
  expect(screen.getByText(/every workspace in Indy’s organization/)).toBeTruthy();
});
