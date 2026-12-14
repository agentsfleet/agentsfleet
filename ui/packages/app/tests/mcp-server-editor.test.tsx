import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { actions, button, change, click, server, workspace } from "./helpers/mcp-management";
import { McpServerEditor } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/McpServerEditor";

function editor() {
  return {server: null, workspace, servers: [server], secrets: ["MY_TOKEN"], close: vi.fn(), saved: vi.fn(), restoreFocus: vi.fn()};
}
async function submit() {await act(async () => {fireEvent.submit(screen.getByRole("dialog").querySelector("form")!);});}

it("suggests a unique normalized slug and submits only the chosen credential fields", async () => {
  const props = editor();
  render(<McpServerEditor {...props} />);
  change("Display name", "Süppôrt tools");
  expect((screen.getByLabelText("Slug") as HTMLInputElement).value).toBe("support-tools-2");
  change("Slug", "custom-tools");
  change("Endpoint URL", server.endpoint_url);
  change("Authentication", "header_secret");
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Enter the header name");
  change("Header name", " X-API-Key ");
  change("Workspace secret", "MY_TOKEN");
  await click(screen.getByRole("checkbox"));
  await submit();
  expect(actions.add).toHaveBeenLastCalledWith(workspace, {display_name: "Süppôrt tools", endpoint_url: server.endpoint_url,
    auth_kind: "header_secret", auth_header: "X-API-Key", secret_name: "MY_TOKEN", enabled: false, slug: "custom-tools"});
  expect(props.saved).toHaveBeenCalledWith(server);
  change("Authentication", "bearer_secret");
  await submit();
  expect(actions.add.mock.lastCall?.[1]).toMatchObject({auth_header: null, secret_name: "MY_TOKEN"});
  change("Authentication", "none");
  await submit();
  expect(actions.add.mock.lastCall?.[1]).toMatchObject({auth_header: null, secret_name: null});
  await click(button("Cancel"));
  expect(props.close).toHaveBeenCalledOnce();
});

it("retains invalid input and focuses the field that needs correction", async () => {
  render(<McpServerEditor {...editor()} />);
  for (const endpoint of ["malformed", "http://example.test", "https://user:pass@example.test"]) {
    change("Endpoint URL", endpoint);
    await submit();
    expect(screen.getByRole("alert").textContent).toContain("HTTPS");
  }
  change("Endpoint URL", server.endpoint_url);
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("display name");
  expect(actions.add).not.toHaveBeenCalled();
  change("Display name", "retained");
  for (const [code, field] of [["UZ-MCP-002", "Slug"], ["UZ-MCP-003", "Endpoint URL"], ["UZ-MCP-004", "Workspace secret"]] as const) {
    if (code === "UZ-MCP-004") {change("Authentication", "bearer_secret"); change("Workspace secret", "MY_TOKEN");}
    actions.add.mockResolvedValueOnce({ok: false, errorCode: code});
    await submit();
    expect(screen.getByRole("alert").textContent).toContain(code);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText(field, {exact: true})));
  }
  actions.add.mockRejectedValueOnce(new Error("private"));
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t save");
  actions.add.mockResolvedValueOnce({ok: false});
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t complete");
});

it("distinguishes an unavailable vault from an empty vault and never enables an unusable reference", () => {
  const props = editor();
  const view = render(<McpServerEditor {...props} secrets={null} />);
  change("Authentication", "header_secret");
  expect((button("Add MCP server") as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole("link", {name: "Check workspace secrets"}).getAttribute("href")).toBe(`/w/${workspace}/secrets`);
  view.rerender(<McpServerEditor {...props} secrets={[]} />);
  expect(screen.getByRole("link", {name: "Add a workspace secret"})).toBeTruthy();
});

it("keeps the draft through a conflict until current settings are explicitly loaded", async () => {
  const props = {...editor(), server: {...server, auth_kind: "header_secret" as const, auth_header: "X-Old", secret_name: "MY_TOKEN"}};
  const view = render(<McpServerEditor {...props} />);
  change("Display name", "My draft");
  actions.edit.mockResolvedValueOnce({ok: false, status: 428});
  await submit(); await submit();
  expect(actions.edit).toHaveBeenCalledOnce();
  expect((screen.getByLabelText("Display name") as HTMLInputElement).value).toBe("My draft");
  await click(button("Refresh current settings"));
  expect(actions.refresh).toHaveBeenCalledTimes(2);
  const latest = {...props.server, etag: '"4"', display_name: "Newer settings"};
  view.rerender(<McpServerEditor {...props} servers={[latest]} />);
  await click(button("Load current settings"));
  expect((screen.getByLabelText("Display name") as HTMLInputElement).value).toBe(latest.display_name);
  await submit();
  expect(actions.edit.mock.lastCall?.slice(0, 3)).toEqual([workspace, server.id, '"4"']);
});

it("holds duplicate submissions and dismissals while a save is outstanding", async () => {
  const props = editor();
  render(<McpServerEditor {...props} />);
  change("Display name", "Pending"); change("Endpoint URL", server.endpoint_url);
  const pending = Promise.withResolvers<unknown>();
  actions.add.mockReturnValueOnce(pending.promise);
  await submit();
  await submit();
  fireEvent.keyDown(document.activeElement!, {key: "Escape"});
  expect(props.close).not.toHaveBeenCalled();
  expect(actions.add).toHaveBeenCalledOnce();
  await act(async () => {pending.resolve({ok: true, data: server});});
  fireEvent.keyDown(document.activeElement!, {key: "Escape"});
  expect(props.close).toHaveBeenCalledOnce();
});
