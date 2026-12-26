import { ServiceMark } from "@agentsfleet/design-system";
import { act, fireEvent, render, screen, within, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { actions, button, change, click, notion, server, workspace } from "./helpers/mcp-management";
import ConnectedAppsLayout from "@/app/(dashboard)/settings/apps/layout";
import { appCatalogue, hostedCatalogue } from "./helpers/hosted-catalogue";
import IntegrationsConnectors from "@/app/(dashboard)/settings/apps/components/IntegrationsConnectors";
import { McpServersSection } from "@/app/(dashboard)/settings/apps/components/McpServersSection";

const renderSection = (rows: typeof server[] | null) => <McpServersSection workspace={workspace} servers={rows} />;

it("recovers unavailable lists, saves a new server, edits it, and removes the confirmed row", async () => {
  const view = render(renderSection(null));
  await click(button("Retry"));
  expect(actions.refresh).toHaveBeenCalledOnce();
  view.rerender(renderSection([]));
  await click(button("Add MCP server"));
  await screen.findByRole("dialog");
  change("Display name", server.display_name); change("Endpoint URL", server.endpoint_url);
  await click(button("Add MCP server"));
  await screen.findByRole("listitem", {name: server.display_name});
  await waitFor(() => expect(document.activeElement).toBe(button("Test connection")));
  await click(button("Edit Support tools"));
  await screen.findByRole("dialog");
  await click(button("Cancel"));
  await click(button("Edit Support tools"));
  await screen.findByRole("dialog");
  change("Display name", "New name");
  actions.edit.mockResolvedValueOnce({ok: true, data: {...server, display_name: "New name"}});
  await click(button("Save changes"));
  expect(screen.getByRole("listitem", {name: "New name"})).toBeTruthy();
  await click(button("Delete New name"));
  await click(button("Cancel"));
  expect(actions.remove).not.toHaveBeenCalled();
  await click(button("Delete New name"));
  actions.remove.mockRejectedValueOnce(new Error("transport"));
  await click(button("Delete server"));
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t delete");
  actions.remove.mockResolvedValueOnce({ok: false, errorCode: "UZ-MCP-001"});
  await click(button("Delete server"));
  expect(screen.getByRole("alert").textContent).toContain("no longer available");
  await click(button("Delete server"));
  await waitFor(() => expect(document.activeElement).toBe(button("Add MCP server")));
  expect(screen.getByText("No MCP servers yet.")).toBeTruthy();
});

it("joins hosted entries by reserved app slug and keeps custom rows editable", () => {
  const owned = {...server, slug: notion.id, has_token: true};
  const custom = {...server, id: "other", slug: "custom-notion", display_name: "Custom Notion", has_token: true};
  render(<McpServersSection workspace={workspace} servers={[server, custom, owned]} hosted={[notion]} />);
  expect(screen.getAllByRole("listitem")).toHaveLength(3);
  expect(within(screen.getByRole("listitem", {name: "Custom Notion"})).getByRole("button", {name: "Edit Custom Notion"})).toBeTruthy();
});

it("serializes pending mutations and surfaces only safe retry, refusal and transport states", async () => {
  const view = render(renderSection([server]));
  const pending = Promise.withResolvers<{ok: boolean; data: {connected: boolean}}>();
  actions.probe.mockReturnValueOnce(pending.promise);
  await click(button("Test connection"));
  await click(button("Testing…"));
  expect(actions.probe).toHaveBeenCalledTimes(1);
  await act(async () => {pending.resolve({ok: true, data: {connected: false}});});
  expect(screen.getByRole("alert").textContent).toBe("Connection failed.");
  actions.probe.mockRejectedValueOnce(new Error("transport"));
  await click(button("Test connection"));
  expect(screen.getByRole("alert").textContent).toMatch(/interrupted/);
  actions.probe.mockResolvedValueOnce({ok: false, errorCode: "UZ-MCP-005", error: "private"});
  await click(button("Test connection"));
  expect(screen.getByRole("alert").textContent).toMatch(/UZ-MCP-005/);
  view.rerender(renderSection([{...server, last_probe_error: "private"}]));
  expect(screen.queryByRole("button", {name: "Retry"})).toBeNull();
  await click(button("Test connection"));
  view.rerender(renderSection([{...server, last_probed_at: "2026-01-01T12:00:00Z"}]));
  expect(screen.getByText("Connected")).toBeTruthy();
  expect(screen.queryByRole("switch")).toBeNull();
});

it("keeps other rows on an edit and preserves an unavailable list while a draft finishes saving", async () => {
  const secondary = {...server, id: "second", slug: "archive", display_name: "Support archive"};
  const view = render(renderSection([server, secondary]));
  expect(screen.getByRole("listitem", {name: server.display_name})).toBeTruthy();
  expect(screen.getByRole("listitem", {name: secondary.display_name})).toBeTruthy();
  await click(button("Edit Support tools"));
  await screen.findByRole("dialog");
  await click(screen.getByRole("checkbox", {name:"Enable for fleets in all workspaces"}));
  await click(button("Save changes"));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("listitem", {name: secondary.display_name})).toBeTruthy();
  await click(button("Edit Support tools"));
  await screen.findByRole("dialog");
  const pending = Promise.withResolvers<unknown>();
  actions.edit.mockReturnValueOnce(pending.promise);
  await click(button("Save changes"));
  view.rerender(renderSection(null));
  await act(async () => {pending.resolve({ok: true, data: server});});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("alert").textContent).toContain("unavailable");
  expect(screen.queryByRole("listitem")).toBeNull();
});

it("adopts another client's probe result even when the settings version stays the same", async () => {
  const view = render(renderSection([server]));
  await click(button("Test connection"));
  expect(screen.getByText("Connected")).toBeTruthy();
  const failed = {...server, last_probed_at: "2026-12-11T01:00:00Z", last_probe_error: "private vendor detail"};
  view.rerender(renderSection([failed]));
  expect(screen.getByText("Connection failed")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).not.toContain("private vendor detail");
  view.rerender(renderSection([{...failed, last_probed_at: "2026-12-11T01:01:00Z", last_probe_error: null}]));
  expect(screen.getByText("Connected")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("opens a hosted preset with inline token input while searching", async () => {
  render(<ConnectedAppsLayout><McpServersSection workspace={workspace} servers={[]} hosted={hostedCatalogue} /></ConnectedAppsLayout>);
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, {target: {value: "nobody"}});
  expect(screen.getByText("No matching MCP servers")).toBeTruthy();
  fireEvent.change(search, {target: {value: "twitter"}});
  const row = screen.getByRole("listitem", {name: "X"});
  expect(screen.queryByRole("listitem", {name: "Notion"})).toBeNull();
  await click(within(row).getByRole("button", {name: "Use X API key"}));
  await screen.findByRole("dialog");
  expect((screen.getByLabelText("Quick setup") as HTMLSelectElement).value).toBe("X");
  expect(screen.getByLabelText("Token or API key")).toBeTruthy();
});

it("describes every published app under its name and finds it by its description and each keyword", () => {
  render(<ConnectedAppsLayout>
    <IntegrationsConnectors workspaceId={workspace} catalog={appCatalogue.filter(app => !app.mcp)} />
    <McpServersSection workspace={workspace} servers={[]} hosted={hostedCatalogue} />
  </ConnectedAppsLayout>);
  const row = (id: string) => document.getElementById("app-" + id)!;
  const lines = appCatalogue.map(app => {
    const line = row(app.id).querySelector("h3, strong")!.nextElementSibling!;
    expect(line.textContent).toContain(app.description);
    return line;
  });
  expect(new Set(lines.map(line => line.className)).size).toBe(1);
  const find = (value: string) => {
    fireEvent.change(screen.getByRole("searchbox"), {target: {value}});
    return appCatalogue.filter(app => !row(app.id).hidden).map(app => app.id);
  };
  for (const app of appCatalogue) {
    for (const words of [app.description, ...app.keywords]) expect(find(words), words).toContain(app.id);
  }
  expect(find("support tickets")).toContain("zoho");
  expect(find("ATLASSIAN")).toContain("jira");
  expect(find("nobody")).toEqual([]);
});

it("shows an app the dashboard has no code for, before and after it is connected", () => {
  const harbor = {...notion, id: "harbor-mcp", display_name: "Harbor", description: "Track shipments", keywords: ["freight"],
    mcp: {resource: "https://mcp.harbor.example/mcp", token: null}};
  const plug = render(<ServiceMark service="another-new-app" />);
  const artwork = plug.container.querySelector("path")!.getAttribute("d");
  plug.unmount();
  const view = render(<McpServersSection workspace={workspace} servers={[]} hosted={[...hostedCatalogue, harbor]} />);
  const row = screen.getByRole("listitem", {name: "Harbor"});
  expect(within(row).getByText(/Track shipments/)).toBeTruthy();
  expect(within(row).getByText("mcp.harbor.example")).toBeTruthy();
  expect(within(row).getByRole("button", {name: "Sign in to Harbor"})).toBeTruthy();
  expect(row.querySelector("path")!.getAttribute("d")).toBe(artwork);
  expect(screen.getByRole("listitem", {name: "Notion"}).querySelector("path")!.getAttribute("d")).not.toBe(artwork);
  view.rerender(<McpServersSection workspace={workspace} hosted={[{...harbor, connected: true}]}
    servers={[{...server, slug: harbor.id, has_token: true, display_name: "Harbor"}]} />);
  const connected = screen.getByRole("listitem", {name: "Harbor"});
  expect(within(connected).getByText("Track shipments")).toBeTruthy();
  expect(within(connected).getByRole("button", {name: "Manage Harbor"})).toBeTruthy();
  expect(connected.querySelector("path")!.getAttribute("d")).toBe(artwork);
});

it("retains the sign-in action on an existing manual connection", () => {
  const manual = {...server, slug: "x", endpoint_url: "https://api.x.com/mcp", has_token: true, enabled: false};
  const view = render(<McpServersSection workspace={workspace} servers={[manual]} hosted={hostedCatalogue} />);
  const row = screen.getByRole("listitem", {name: server.display_name});
  expect(within(row).getByText("Search public posts")).toBeTruthy();
  expect(within(row).getByRole("button", {name: "Sign in to X"})).toBeTruthy();
  expect(within(row).getByRole("button", {name: "Edit Support tools"})).toBeTruthy();
  expect(within(row).getByText("Disabled for fleets")).toBeTruthy();
  expect(row.querySelector("#app-x-mcp")).toBeTruthy();
  view.rerender(<McpServersSection workspace={workspace} servers={[manual]} hosted={hostedCatalogue.map(app => ({...app, configured: false}))} />);
  expect(within(row).queryByRole("button", {name: "Sign in to X"})).toBeNull();
  expect(row.querySelector("#app-x-mcp")).toBeTruthy();
});

it("deletes an organization MCP server without an explicit workspace parameter", async () => {
  render(<McpServersSection servers={[server]} />);
  await click(button("Delete Support tools"));
  await click(button("Delete server"));
  expect(actions.remove).toHaveBeenCalledWith(server.id, undefined);
});

it("prevents direct MCP removal with a blank workspace", async () => {
  render(<McpServersSection organization="Indy" workspace=" " servers={[server]} />);
  await click(button("Delete Support tools"));
  expect(screen.getByText(/Indy’s organization/)).toBeTruthy();
  await click(button("Delete server"));
  expect(screen.getByRole("alert").textContent).toContain("Invalid workspace");
  expect(actions.remove).not.toHaveBeenCalled();
});
