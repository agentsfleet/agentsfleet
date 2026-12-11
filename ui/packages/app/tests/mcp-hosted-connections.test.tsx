import { act, render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { actions, button, click, notion, server, workspace } from "./helpers/mcp-management";
import { McpServersSection } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/McpServersSection";
import { HostedMcpConnection } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/HostedMcpConnection";

it("requires configuration and redirects only after a successful provider start", async () => {
  const view = render(<HostedMcpConnection entry={{...notion, configured: false}} workspace={workspace} />);
  expect(screen.getByText("Requires platform setup")).toBeTruthy();
  view.rerender(<HostedMcpConnection entry={notion} workspace={workspace} />);
  actions.connect.mockResolvedValueOnce({ok: false});
  await click(button("Sign in to Notion"));
  expect(screen.getByRole("alert").textContent).toMatch(/could not start/);
  actions.connect.mockRejectedValueOnce(new Error("interrupted"));
  await click(button("Sign in to Notion"));
  expect(screen.getByRole("alert").textContent).toMatch(/interrupted/);
  const destination = vi.spyOn(window.location, "assign").mockImplementation(() => {});
  actions.connect.mockResolvedValueOnce({ok: true, data: {install_url: "/consent"}});
  await click(button("Sign in to Notion"));
  expect(destination).toHaveBeenCalledWith("/consent");
  destination.mockRestore();
});

it("keeps provider failures recoverable and keeps fleet access independent of testing", async () => {
  const entry = {...notion, connected: true};
  const managed = {...server, display_name: "Notion", slug: notion.id, secret_name: notion.id};
  render(<McpServersSection hosted={[entry]} workspace={workspace} servers={[managed]} secrets={[]} />);
  const row = within(screen.getByRole("listitem", {name: "Notion"}));
  const pending = Promise.withResolvers<unknown>();
  actions.probe.mockReturnValueOnce(pending.promise);
  await click(button("Test connection"));
  await click(button("Testing…"));
  expect(actions.probe).toHaveBeenCalledOnce();
  await act(async () => {pending.resolve({ok: false, errorCode: "UZ-MCP-005"});});
  expect(screen.getByRole("alert").textContent).toMatch(/UZ-MCP-005/);
  expect(row.getAllByRole("button")).toHaveLength(3);
  await click(button("Test connection"));
  expect(row.getByText("Connected")).toBeTruthy();
  await click(button("Edit Notion"));
  await screen.findByRole("dialog");
  expect(screen.getByLabelText("Endpoint URL").hasAttribute("readonly")).toBe(true);
  await click(screen.getByRole("checkbox", {name:"Enable for all fleets"}));
  actions.edit.mockResolvedValueOnce({ok: true, data:{...managed, enabled:true}});
  await click(button("Save changes"));
  expect(actions.edit).toHaveBeenCalledWith(workspace, managed.id, managed.etag, {display_name:"Notion", enabled:true});
  await click(button("Delete Notion"));
  await click(button("Cancel"));
  expect(actions.disconnect).not.toHaveBeenCalled();
  await click(button("Delete Notion"));
  actions.disconnect.mockResolvedValueOnce({ok:false, status:428});
  await click(button("Delete server"));
  expect(screen.getByRole("alert").textContent).toMatch(/changed elsewhere/);
  actions.disconnect.mockResolvedValueOnce({ok:true});
  await click(button("Delete server"));
  expect(actions.disconnect).toHaveBeenLastCalledWith(notion.id, workspace);
  expect(actions.remove).not.toHaveBeenCalled();
});

it("refreshes a connected provider whose MCP settings have not loaded", async () => {
  render(<HostedMcpConnection entry={{...notion, connected: true}} workspace={workspace} />);
  expect(screen.getByText("Connection settings unavailable")).toBeTruthy();
  await click(button("Refresh settings"));
  expect(actions.refresh).toHaveBeenCalledOnce();
  expect(actions.connect).not.toHaveBeenCalled();
});
