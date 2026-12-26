import { tokenPresets } from "@/app/(dashboard)/w/[workspaceId]/integrations/mcp-presets";
import { hostedCatalogue } from "./helpers/hosted-catalogue";
import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { actions, button, change, click, server, workspace } from "./helpers/mcp-management";
import { McpServerEditor } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/McpServerEditor";

vi.mock("@/components/domain/shared/dialogs/AddSecretFormDynamic", () => ({
  default: ({initialName, onCancel, onDone}: {initialName: string; onCancel: () => void; onDone: (name: string) => void}) => <>
    <output>{initialName || "No suggested name"}</output>
    <button onClick={onCancel}>Back to server</button>
    <button onClick={() => onDone("fresh-token")}>Save token</button>
  </>,
}));

function editor() {
  return {presets: tokenPresets(hostedCatalogue), server: null, workspace, servers: [server], close: vi.fn(), saved: vi.fn(), restoreFocus: vi.fn()};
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
  await screen.findByRole("option", {name: "MY_TOKEN"});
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
  expect(actions.names).toHaveBeenCalledExactlyOnceWith(workspace);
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
    if (code === "UZ-MCP-004") {
      change("Authentication", "bearer_secret");
      await screen.findByRole("option", {name: "MY_TOKEN"});
      change("Workspace secret", "MY_TOKEN");
    }
    actions.add.mockResolvedValueOnce({ok: false, errorCode: code});
    await submit();
    expect(screen.getByRole("alert").textContent).toContain(code);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText(field, {exact: true})));
  }
  expect(actions.names).toHaveBeenCalledTimes(2);
  expect(actions.refresh).not.toHaveBeenCalled();
  actions.add.mockRejectedValueOnce(new Error("private"));
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t save");
  actions.add.mockResolvedValueOnce({ok: false});
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t complete");
});

it("leaves every length to the server and shows the server's own sentence", async () => {
  render(<McpServerEditor {...editor()} />);
  const name = "n".repeat(129), url = `https://mcp.example.test/${"p".repeat(3_000)}`, slug = "s".repeat(33);
  change("Display name", name);
  change("Endpoint URL", url);
  for (const label of ["Display name", "Endpoint URL", "Slug"]) {
    expect(screen.getByLabelText(label, {exact: true}).hasAttribute("maxlength")).toBe(false);
  }
  actions.add.mockResolvedValueOnce({ok: false, status: 400, errorCode: "UZ-REQ-001", error: "MCP display name must be 1-128 characters"});
  await submit();
  expect(screen.getByRole("alert").textContent).toBe("MCP display name must be 1-128 characters");
  expect(screen.getByRole("dialog").querySelector("details")?.open).toBe(false);
  actions.add.mockResolvedValueOnce({ok: false, status: 400, errorCode: "UZ-MCP-003", error: "That address is longer than 2,668 bytes."});
  await submit();
  expect(screen.getByRole("alert").textContent).toBe("That address is longer than 2,668 bytes. (UZ-MCP-003)");
  // The refused slug is in the section that was closed.
  change("Slug", slug);
  actions.add.mockResolvedValueOnce({ok: false, status: 400, errorCode: "UZ-REQ-001", error: "MCP slug must be 1-32 lowercase letters, digits, or hyphens"});
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("MCP slug must be 1-32");
  expect(screen.getByRole("dialog").querySelector("details")?.open).toBe(true);
  expect(actions.add).toHaveBeenLastCalledWith(workspace, expect.objectContaining({display_name: name, endpoint_url: url, slug}));
});

it("distinguishes an unavailable vault from an empty vault and never enables an unusable reference", async () => {
  actions.names.mockRejectedValueOnce(new Error("private")).mockResolvedValueOnce([]);
  render(<McpServerEditor {...editor()} />);
  change("Authentication", "header_secret");
  expect((button("Add MCP server") as HTMLButtonElement).disabled).toBe(true);
  expect((await screen.findByRole("link", {name: "Check workspace secrets"})).getAttribute("href")).toBe(`/w/${workspace}/secrets`);
  expect(screen.queryByText("private")).toBeNull();
  await click(button("Retry loading secrets"));
  expect(screen.getByRole("button", {name: "Add a workspace secret"})).toBeTruthy();
});

it("reads once per open editor and ignores a late response from a closed editor", async () => {
  const props = {...editor(), server: {...server, auth_kind: "bearer_secret" as const, secret_name: "MY_TOKEN"}};
  const slow = Promise.withResolvers<string[]>();
  actions.names.mockReturnValueOnce(slow.promise);
  const first = render(<StrictMode><McpServerEditor {...props} /></StrictMode>);
  expect(actions.names).toHaveBeenCalledOnce();
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(true);
  await submit();
  expect(actions.edit).not.toHaveBeenCalled();
  first.unmount();
  render(<McpServerEditor {...props} />);
  await screen.findByRole("option", {name: "MY_TOKEN"});
  await act(async () => {slow.resolve(["STALE"]);});
  expect(screen.queryByText("STALE")).toBeNull();
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(false);
  expect(actions.names).toHaveBeenCalledTimes(2);
});

it("keeps the draft through a conflict until current settings are explicitly loaded", async () => {
  const props = {...editor(), server: {...server, auth_kind: "header_secret" as const, auth_header: "X-Old", secret_name: "MY_TOKEN"}};
  const view = render(<McpServerEditor {...props} />);
  await screen.findByRole("option", {name: "MY_TOKEN"});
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

it.each([
  ["Apollo", "https://mcp.apollo.io/mcp", "header_secret", "X-Api-Key"],
  ["Buffer", "https://mcp.buffer.com/mcp", "bearer_secret", null],
  ["X", "https://api.x.com/mcp", "bearer_secret", null],
])("requires an explicit token and opens %s to every fleet at once", async (name, url, kind, header) => {
  render(<McpServerEditor {...editor()} />);
  expect(actions.names).not.toHaveBeenCalled();
  change("Quick setup", name!);
  await screen.findByRole("option", {name: "MY_TOKEN"});
  expect(screen.getByText(url!)).toBeTruthy();
  expect(screen.getByRole("checkbox", {name: "Enable for all fleets"}).getAttribute("aria-checked")).toBe("true");
  expect(screen.queryByLabelText("Endpoint URL")).toBeNull();
  await submit();
  expect(actions.add).not.toHaveBeenCalled();
  change("Workspace secret", "MY_TOKEN");
  await submit();
  expect(actions.add).toHaveBeenCalledExactlyOnceWith(workspace, {display_name: name, slug: name!.toLowerCase(),
    auth_kind: kind, auth_header: header, endpoint_url: url, secret_name: "MY_TOKEN", enabled: true});
});

it("never carries a selected token to another destination and keeps the custom draft", async () => {
  actions.names.mockResolvedValueOnce([{name: "CUSTOM", host: "example.test"}, {name: "X_ONLY", host: "api.x.com"}, {name: "MCP", host: null}]);
  render(<McpServerEditor {...editor()} />);
  change("Display name", "Internal");
  change("Endpoint URL", "https://example.test/mcp");
  change("Slug", "internal-v2");
  change("Authentication", "bearer_secret");
  await screen.findByRole("option", {name: "CUSTOM"});
  change("Workspace secret", "CUSTOM");
  change("Quick setup", "X");
  expect(screen.queryByRole("option", {name: "CUSTOM"})).toBeNull();
  expect(screen.getByRole("option", {name: "X_ONLY"})).toBeTruthy();
  change("Workspace secret", "MCP");
  change("Quick setup", "Buffer");
  expect(screen.queryByRole("option", {name: "X_ONLY"})).toBeNull();
  await submit();
  change("Quick setup", "");
  expect((screen.getByLabelText("Display name") as HTMLInputElement).value).toBe("Internal");
  expect((screen.getByLabelText("Slug") as HTMLInputElement).value).toBe("internal-v2");
  await submit();
  change("Workspace secret", "MCP");
  change("Endpoint URL", "https://elsewhere.example/mcp");
  await submit();
  expect(actions.names).toHaveBeenCalledOnce();
  expect(actions.add).not.toHaveBeenCalled();
});

it("takes you back to a selected workspace token without losing settings", async () => {
  const preset = tokenPresets(hostedCatalogue).find(item => item.id === "x-mcp");
  if (!preset) throw new Error("Missing X preset");
  render(<McpServerEditor {...editor()} initialPreset={preset} />);
  await screen.findByRole("option", {name: "MY_TOKEN"});
  await click(button("Add a workspace secret"));
  expect(screen.getByText("x-mcp-token")).toBeTruthy();
  await click(button("Back to server"));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Workspace secret")));
  await click(button("Add a workspace secret"));
  fireEvent.keyDown(screen.getByRole("dialog"), {key: "Escape"});
  await screen.findByRole("button", {name: "Add a workspace secret"});
  await click(button("Add a workspace secret"));
  await click(button("Save token"));
  expect((screen.getByLabelText("Workspace secret") as HTMLSelectElement).value).toBe("fresh-token");
  await submit();
  expect(actions.add).toHaveBeenCalledWith(workspace, expect.objectContaining({endpoint_url: "https://api.x.com/mcp", secret_name: "fresh-token"}));
  expect(actions.names).toHaveBeenCalledOnce();
});

it("returns focus to visible editor controls after invalid data or a cancelled custom secret", async () => {
  render(<McpServerEditor {...editor()} presets={undefined} />);
  const slug = screen.getByLabelText("Slug");
  const advanced = slug.closest("details");
  expect(advanced?.hasAttribute("open")).toBe(false);
  fireEvent.invalid(screen.getByLabelText("Display name"));
  expect(advanced?.hasAttribute("open")).toBe(false);
  fireEvent.invalid(slug);
  expect(advanced?.hasAttribute("open")).toBe(true);
  change("Authentication", "bearer_secret");
  await screen.findByRole("option", {name: "MY_TOKEN"});
  await click(button("Add a workspace secret"));
  expect(screen.getByText("No suggested name")).toBeTruthy();
  await click(button("Back to server"));
  expect((screen.getByLabelText("Workspace secret") as HTMLSelectElement).value).toBe("");
});

it("blocks saving when the selected token disappeared from the workspace", async () => {
  actions.names.mockResolvedValueOnce([]);
  const draft = {...server, auth_kind: "bearer_secret" as const, secret_name: "removed-token"};
  render(<McpServerEditor {...editor()} server={draft} />);
  expect((await screen.findByRole("alert")).textContent).toBe("Choose an API token for this host or an MCP-only token.");
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(true);
  await submit();
  expect(actions.edit).not.toHaveBeenCalled();
});
