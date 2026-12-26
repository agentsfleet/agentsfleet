import React from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const { create, replace, refresh, analytics } = vi.hoisted(() => ({
  create: vi.fn(),
  replace: vi.fn(),
  refresh: vi.fn(),
  analytics: vi.fn(),
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ refresh }) }));
vi.mock("../actions", () => ({ createSecretAction: create, replaceSecretAction: replace }));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: analytics }));

import { EVENTS } from "@/lib/analytics/events";
import AddSecretForm from "./AddSecretForm";
import { buildPayload, canonicalizeHost } from "./secret-form-schema";

const WORKSPACE = "ws_add_test";
const TOKEN = "tok_live_sample_value";

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

function renderForm(onDone = vi.fn()) {
  return render(<AddSecretForm workspaceId={WORKSPACE} onDone={onDone} />);
}

it("saves a shape with its Sends to host", async () => {
  create.mockResolvedValue({ ok: true, data: { name: "grafana" } });
  const onDone = vi.fn();
  renderForm(onDone);

  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "grafana" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "https://RANDY.GRAFANA.NET/api" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "grafana",
      kind: "custom_secret",
      data: { token: TOKEN, host: "randy.grafana.net" },
    }),
  );
  await waitFor(() => expect(onDone).toHaveBeenCalledWith("grafana"));
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(analytics).toHaveBeenCalledWith(EVENTS.secret_added, { secret_name: "grafana" });
  // The secret value must never reach analytics.
  expect(JSON.stringify(analytics.mock.calls)).not.toContain(TOKEN);
});

it("rejects an invalid host and uppercase secret names without submitting", async () => {
  renderForm();

  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Bad_Name" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "not a host" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  expect(await screen.findByText(/Lowercase letters, numbers, and dashes only/)).toBeTruthy();
  expect(screen.getByText(/Enter a valid hostname/)).toBeTruthy();
  expect(create).not.toHaveBeenCalled();
});

it("sends a name of any length and shows the server's own sentence when it is too long", async () => {
  create.mockResolvedValue({ ok: false, status: 400, errorCode: "UZ-REQ-001", error: "a secret name is 1 to 64 lowercase letters, digits or `-`" });
  renderForm();
  const name = "a".repeat(65);
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: name } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "api.example.com" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Couldn't store the secret — a secret name is 1 to 64 lowercase letters, digits or `-`.")).toBeTruthy();
  expect(create).toHaveBeenCalledWith(WORKSPACE, expect.objectContaining({ name }));
});

it("supports Username and password and Custom headers shapes", async () => {
  create.mockResolvedValue({ ok: true, data: { name: "basic-auth" } });
  renderForm();

  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "basic-auth" } });
  fireEvent.click(screen.getByRole("radio", { name: "Username and password" }));
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "auth.example.com" } });
  fireEvent.change(screen.getByLabelText("Username"), { target: { value: "ops" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "pw-secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "basic-auth",
      kind: "custom_secret",
      data: { username: "ops", password: "pw-secret", host: "auth.example.com" },
    }),
  );

  create.mockClear();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "elastic" } });
  fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "es.example.com" } });
  fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "X-API-Key" } });
  fireEvent.change(screen.getByLabelText("Header 1 value"), { target: { value: "es-key" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "elastic",
      kind: "custom_secret",
      data: { headers: { "X-API-Key": "es-key" }, host: "es.example.com" },
    }),
  );
});

it("refuses Host header and duplicate custom header names before submitting", async () => {
  renderForm();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "custom-hdr" } });
  fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
  fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "Host" } });
  fireEvent.change(screen.getByLabelText("Header 1 value"), { target: { value: "evil.example" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  expect(await screen.findByText("Host header is not allowed")).toBeTruthy();
  expect(create).not.toHaveBeenCalled();

  fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "X-Key" } });
  fireEvent.click(screen.getByRole("button", { name: /Add header/ }));
  fireEvent.change(screen.getByLabelText("Header 2 name"), { target: { value: "x-key" } });
  fireEvent.change(screen.getByLabelText("Header 2 value"), { target: { value: "v2" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  expect(await screen.findByText("Duplicate header name")).toBeTruthy();
  expect(create).not.toHaveBeenCalled();
});

it("validates malformed URLs, missing shape fields, header errors, replace mode, and failures", async () => {
  const onCancel = vi.fn();
  render(<AddSecretForm workspaceId={WORKSPACE} onCancel={onCancel} showValueNotice={false} />);
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Secret name is required")).toBeTruthy();
  expect(screen.getByText("Token is required")).toBeTruthy();

  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "bad-url" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "https://[" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText(/Enter a valid hostname/)).toBeTruthy();
  expect(screen.getByText("Token is required")).toBeTruthy();

  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "api..example.com" } });
  fireEvent.click(screen.getByRole("radio", { name: "Username and password" }));
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Username is required")).toBeTruthy();
  expect(screen.getByText("Password is required")).toBeTruthy();

  fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Header name is required")).toBeTruthy();
  expect(screen.getByText("Value is required")).toBeTruthy();

  fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "Bad Header" } });
  fireEvent.click(screen.getByRole("button", { name: /Add header/ }));
  fireEvent.click(screen.getByRole("button", { name: "Remove header 2" }));
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Invalid HTTP header name")).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(onCancel).toHaveBeenCalledTimes(1);
  cleanup();

  create
    .mockResolvedValueOnce({ ok: false, status: 500, error: "" })
    .mockRejectedValueOnce(new Error("network down"));
  renderForm();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "new-one" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "api.example.com" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });

  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText(/Couldn't store the secret/i)).toBeTruthy();
  expect(analytics).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText(/could not be confirmed/)).toBeTruthy();
  cleanup();

  replace.mockResolvedValueOnce({ ok: true, data: { name: "grafana" } });
  render(<AddSecretForm workspaceId={WORKSPACE} mode="replace" initialName="grafana" initialHost="randy.grafana.net" />);
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Replace value" }));
  await waitFor(() => expect(replace).toHaveBeenCalledWith(WORKSPACE, "grafana", { token: TOKEN, host: "randy.grafana.net" }));
});

it("accepts and round-trips bare IPv6 hosts stored by the backend when editing", async () => {
  replace.mockResolvedValueOnce({ ok: true, data: { name: "ipv6-api" } });
  render(<AddSecretForm workspaceId={WORKSPACE} mode="replace" initialName="ipv6-api" initialHost="2606:4700:4700::1111" />);
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Replace value" }));
  await waitFor(() =>
    expect(replace).toHaveBeenCalledWith(WORKSPACE, "ipv6-api", { token: TOKEN, host: "2606:4700:4700::1111" }),
  );
  cleanup();

  create.mockResolvedValueOnce({ ok: true, data: { name: "ipv6-bracketed" } });
  renderForm();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "ipv6-bracketed" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "[2606:4700:4700::1111]" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "ipv6-bracketed",
      kind: "custom_secret",
      data: { token: TOKEN, host: "2606:4700:4700::1111" },
    }),
  );
});

it("requires a destination host and refuses URL credentials, non-HTTP(S) schemes, and malformed hosts", async () => {
  renderForm();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "scoped-api" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  expect(await screen.findByText("Destination host is required")).toBeTruthy();
  expect(create).not.toHaveBeenCalled();

  for (const invalid of [
    "https://user:pass@api.example.com",
    "https://@api.example.com",
    "ftp://api.example.com",
    "api.example.com..",
    ".api.example.com",
  ]) {
    fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: invalid } });
    fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
    expect(await screen.findByText(/Enter a valid hostname or HTTP\(S\) URL without credentials/)).toBeTruthy();
    expect(create).not.toHaveBeenCalled();
  }

  create.mockResolvedValueOnce({ ok: true, data: { name: "scoped-api" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "http://API.Example.com.:8080/v1" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));
  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "scoped-api",
      kind: "custom_secret",
      data: { token: TOKEN, host: "api.example.com" },
    }),
  );
  cleanup();

  // Legacy hostless secret replacement requires adding a destination host.
  replace.mockResolvedValueOnce({ ok: true, data: { name: "legacy-token" } });
  render(<AddSecretForm workspaceId={WORKSPACE} mode="replace" initialName="legacy-token" initialHost="" />);
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Replace value" }));
  expect(await screen.findByText("Destination host is required")).toBeTruthy();
  expect(replace).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "legacy.example.com" } });
  fireEvent.click(screen.getByRole("button", { name: "Replace value" }));
  await waitFor(() =>
    expect(replace).toHaveBeenCalledWith(WORKSPACE, "legacy-token", { token: TOKEN, host: "legacy.example.com" }),
  );
});

it("canonicalizes hosts including bare IPv6 and omits invalid host in buildPayload", () => {
  expect(canonicalizeHost("   ")).toBeNull();
  expect(canonicalizeHost("2001:db8::1")).toBe("2001:db8::1");
  expect(canonicalizeHost("api.example.com:8080")).toBe("api.example.com");
  for (const malformed of [
    "https:/@api.example.com?://x",
    "https:\\@api.example.com?://x",
    "https:@api.example.com?://x",
    "https:\\@api.example.com",
    "https:///api.example.com?://x",
    "\\evil.example.com",
    "https://",
    "https://.",
    "ftp://api.example.com",
    "api.example.com:8080:9090",
  ]) {
    expect(canonicalizeHost(malformed), malformed).toBeNull();
  }
  expect(buildPayload({
    name: "x",
    shape: "token",
    host: "",
    secretValue: "v",
    username: "",
    password: "",
    headers: [],
  })).toEqual({ token: "v" });
});
