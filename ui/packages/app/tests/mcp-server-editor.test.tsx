import { tokenPresets } from "@/app/(dashboard)/settings/apps/mcp-presets";
import { hostedCatalogue } from "./helpers/hosted-catalogue";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { actions, button, change, click, server, workspace } from "./helpers/mcp-management";
import { failure } from "@/app/(dashboard)/settings/apps/components/mcp-errors";
import { McpServerEditor } from "@/app/(dashboard)/settings/apps/components/McpServerEditor";

function editor() {
  return {presets: tokenPresets(hostedCatalogue), server: null, workspace, servers: [server], close: vi.fn(), saved: vi.fn(), restoreFocus: vi.fn()};
}
async function submit() {await act(async () => {fireEvent.submit(screen.getByRole("dialog").querySelector("form")!);});}

it("suggests a unique normalized slug and submits inline write-only credentials", async () => {
  const props = editor();
  render(<McpServerEditor {...props} />);
  change("Display name", "Süppôrt tools");
  expect((screen.getByLabelText("Slug") as HTMLInputElement).value).toBe("support-tools-2");
  change("Slug", "custom-tools");
  change("Endpoint URL", server.endpoint_url);
  change("Authentication", "header_secret");
  expect((button("Add MCP server") as HTMLButtonElement).disabled).toBe(true);
  change("Header value", "hdr-secret-val");
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Enter the header name");
  change("Header name", " X-API-Key ");
  change("Header value", "hdr-secret-val");
  await click(screen.getByRole("checkbox"));
  await submit();
  expect(actions.add).toHaveBeenLastCalledWith({
    display_name: "Süppôrt tools",
    endpoint_url: server.endpoint_url,
    auth_kind: "header_secret",
    auth_header: "X-API-Key",
    credential: "hdr-secret-val",
    enabled: false,
    slug: "custom-tools",
  }, workspace);
  expect(props.saved).toHaveBeenCalledWith(server);
  // Changing auth kind clears the unsaved token field.
  change("Authentication", "bearer_secret");
  expect((screen.getByLabelText("Token or API key") as HTMLInputElement).value).toBe("");
  change("Token or API key", "bearer-secret-val");
  await submit();
  expect(actions.add.mock.lastCall?.[0]).toMatchObject({auth_header: null, credential: "bearer-secret-val"});
  expect((screen.getByLabelText("Token or API key") as HTMLInputElement).value).toBe("");
  change("Authentication", "none");
  await submit();
  expect(actions.add.mock.lastCall?.[0]).toMatchObject({auth_header: null, credential: null});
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
  for (const [code, field] of [["UZ-MCP-002", "Slug"], ["UZ-MCP-003", "Endpoint URL"], ["UZ-MCP-004", "Token or API key"]] as const) {
    if (code === "UZ-MCP-004") {
      change("Authentication", "bearer_secret");
      change("Token or API key", "tok-1");
    }
    actions.add.mockResolvedValueOnce({ok: false, errorCode: code});
    await submit();
    expect(screen.getByRole("alert").textContent).toContain(code);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText(field, {exact: true})));
  }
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
  expect(actions.add).toHaveBeenLastCalledWith(expect.objectContaining({display_name: name, endpoint_url: url, slug}), workspace);
});

it("keeps saved token on blank edit when destination matches and requires rotation on routing change", async () => {
  const existing = {
    ...server,
    endpoint_url: "https://mcp.example.test/support",
    auth_kind: "header_secret" as const,
    auth_header: "X-Api-Key",
    has_token: true,
  };
  render(<McpServerEditor {...editor()} server={existing} />);
  // Case-insensitive header name & normalized URL allow blank token edit (keeps saved token).
  change("Endpoint URL", "https://MCP.EXAMPLE.TEST:443/support");
  change("Header name", "x-api-key");
  change("Display name", "Renamed support");
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(false);
  await submit();
  expect(actions.edit).toHaveBeenLastCalledWith(
    existing.id,
    existing.etag,
    {
      display_name: "Renamed support",
      endpoint_url: "https://MCP.EXAMPLE.TEST:443/support",
      auth_kind: "header_secret",
      auth_header: "x-api-key",
      enabled: false,
    },
    workspace,
  );
  // Changing the endpoint requires entering a new token.
  change("Endpoint URL", "https://other.example.test/support");
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(true);
  await submit();
  expect(screen.getByRole("alert").textContent).toContain("Enter a token for the new endpoint or authentication settings.");
  change("Header value", "rotated-val");
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(false);
  await submit();
  expect(actions.edit).toHaveBeenLastCalledWith(
    existing.id,
    existing.etag,
    expect.objectContaining({endpoint_url: "https://other.example.test/support", credential: "rotated-val"}),
    workspace,
  );
  // Saving with no authentication removes the saved token.
  change("Authentication", "none");
  expect(screen.getByText("Saving with no authentication removes the saved token.")).toBeTruthy();
  await submit();
  expect(actions.edit).toHaveBeenLastCalledWith(
    existing.id,
    existing.etag,
    expect.objectContaining({auth_kind: "none", auth_header: null, credential: null}),
    workspace,
  );
});

it("keeps the draft through a conflict until current settings are explicitly loaded", async () => {
  const props = {...editor(), server: {...server, auth_kind: "header_secret" as const, auth_header: "X-Old", has_token: true}};
  const view = render(<McpServerEditor {...props} />);
  change("Display name", "My draft");
  change("Header value", "unsaved-token");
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
  expect((screen.getByLabelText("Header value") as HTMLInputElement).value).toBe("");
  await submit();
  expect(actions.edit.mock.lastCall?.slice(0, 2)).toEqual([server.id, '"4"']);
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
  ["Apollo", "https://mcp.apollo.io/mcp", "header_secret", "X-Api-Key", "Header value"],
  ["Buffer", "https://mcp.buffer.com/mcp", "bearer_secret", null, "Token or API key"],
  ["X", "https://api.x.com/mcp", "bearer_secret", null, "Token or API key"],
])("requires an inline token and opens %s to every fleet at once", async (name, url, kind, header, label) => {
  render(<McpServerEditor {...editor()} />);
  change("Quick setup", name!);
  expect(screen.getByText(url!)).toBeTruthy();
  expect(screen.getByRole("checkbox", {name: "Enable for fleets in all workspaces"}).getAttribute("aria-checked")).toBe("true");
  expect(screen.queryByLabelText("Endpoint URL")).toBeNull();
  await submit();
  expect(actions.add).not.toHaveBeenCalled();
  change(label!, "inline-token-value");
  await submit();
  expect(actions.add).toHaveBeenCalledExactlyOnceWith({
    display_name: name,
    slug: name!.toLowerCase(),
    auth_kind: kind,
    auth_header: header,
    endpoint_url: url,
    credential: "inline-token-value",
    enabled: true,
  }, workspace);
});

it("clears the unsaved token across preset switches while keeping the custom draft", async () => {
  render(<McpServerEditor {...editor()} />);
  change("Display name", "Internal");
  change("Endpoint URL", "https://example.test/mcp");
  change("Slug", "internal-v2");
  change("Authentication", "bearer_secret");
  change("Token or API key", "custom-tok");
  change("Quick setup", "X");
  expect((screen.getByLabelText("Token or API key") as HTMLInputElement).value).toBe("");
  change("Token or API key", "x-tok");
  change("Quick setup", "Buffer");
  expect((screen.getByLabelText("Token or API key") as HTMLInputElement).value).toBe("");
  await submit();
  change("Quick setup", "");
  expect((screen.getByLabelText("Display name") as HTMLInputElement).value).toBe("Internal");
  expect((screen.getByLabelText("Slug") as HTMLInputElement).value).toBe("internal-v2");
  expect((screen.getByLabelText("Token or API key") as HTMLInputElement).value).toBe("");
  expect(actions.add).not.toHaveBeenCalled();
});

it("opens the Advanced section when slug is invalid", () => {
  render(<McpServerEditor {...editor()} presets={undefined} />);
  const slug = screen.getByLabelText("Slug");
  const advanced = slug.closest("details");
  expect(advanced?.hasAttribute("open")).toBe(false);
  fireEvent.invalid(screen.getByLabelText("Display name"));
  expect(advanced?.hasAttribute("open")).toBe(false);
  fireEvent.invalid(slug);
  expect(advanced?.hasAttribute("open")).toBe(true);
});

it("requires a token when editing an authenticated server whose saved token is absent", async () => {
  const draft = {...server, auth_kind: "bearer_secret" as const, has_token: false};
  render(<McpServerEditor {...editor()} server={draft} />);
  expect((button("Save changes") as HTMLButtonElement).disabled).toBe(true);
  await submit();
  expect(screen.getByRole("alert").textContent).toBe("Enter a token or API key.");
  expect(actions.edit).not.toHaveBeenCalled();
});

it("ignores invalid auth kinds and rejects prototype keys in mcp error lookup", () => {
  render(<McpServerEditor {...editor()} presets={undefined} />);
  const select = screen.getByLabelText("Authentication") as HTMLSelectElement;
  fireEvent.change(select, { target: { value: "invalid_kind" } });
  expect(select.value).toBe("none");
  expect(failure({ ok: false, error: "", errorCode: "constructor" })).toBe("Couldn’t complete the request. Try again.");
  expect(failure({ ok: false, error: "", errorCode: "toString" })).toBe("Couldn’t complete the request. Try again.");
});

it.each([
  "https://other.example.test/tools",
  "https://calendar.example.test/other",
  "https://calendar.example.test/tools?tenant=another",
  "https://calendar.example.test:9443/tools",
  "https://",
])("discards the typed bearer credential when the URL changes to %s", async next => {
  render(<McpServerEditor {...editor()} />);
  change("Display name", "Calendar");
  change("Endpoint URL", "https://calendar.example.test/tools");
  change("Authentication", "bearer_secret");
  change("Token or API key", "calendar-fixture");
  change("Endpoint URL", next);
  expect(screen.getByLabelText("Token or API key")).toHaveProperty("value", "");
  expect(button("Add MCP server")).toHaveProperty("disabled", true);
  await submit();
  expect(actions.add).not.toHaveBeenCalled();
  change("Endpoint URL", "https://calendar.example.test/tools");
  expect(screen.getByLabelText("Token or API key")).toHaveProperty("value", "");
});

it("preserves a rotation for equivalent destinations but requires re-entry after a header change", async () => {
  const existing = {...server, auth_kind: "header_secret" as const, auth_header: "X-Api-Key",
    endpoint_url: "https://calendar.example.test/tools", has_token: true};
  render(<McpServerEditor {...editor()} server={existing} />);
  change("Header value", "calendar-fixture");
  change("Display name", "My calendar");
  change("Endpoint URL", "https://CALENDAR.example.test:443/tools");
  change("Header name", "x-api-key");
  expect(screen.getByLabelText("Header value")).toHaveProperty("value", "calendar-fixture");
  change("Header name", "X-Other");
  expect(screen.getByLabelText("Header value")).toHaveProperty("value", "");
  await submit();
  expect(actions.edit).not.toHaveBeenCalled();
  change("Header value", "other-fixture");
  await submit();
  expect(actions.edit.mock.lastCall?.[2]).toMatchObject({credential: "other-fixture", auth_header: "X-Other"});
});
