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

import AddSecretForm from "./AddSecretForm";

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

it("supports Username and password and Custom headers shapes", async () => {
  create.mockResolvedValue({ ok: true, data: { name: "basic-auth" } });
  renderForm();

  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "basic-auth" } });
  fireEvent.click(screen.getByRole("radio", { name: "Username and password" }));
  fireEvent.change(screen.getByLabelText("Username"), { target: { value: "ops" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "pw-secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  await waitFor(() =>
    expect(create).toHaveBeenCalledWith(WORKSPACE, {
      name: "basic-auth",
      kind: "custom_secret",
      data: { username: "ops", password: "pw-secret" },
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

it("prompts to replace when another secret holds the host (UZ-VAULT-007) and retries with replaces", async () => {
  create
    .mockResolvedValueOnce({
      ok: false,
      status: 409,
      errorCode: "UZ-VAULT-007",
      error: "secret 'old-grafana' already signs in to randy.grafana.net; pass replaces: \"old-grafana\" (or --replace old-grafana) to replace it",
    })
    .mockResolvedValueOnce({ ok: true, data: { name: "grafana" } });

  renderForm();
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "grafana" } });
  fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: "randy.grafana.net" } });
  fireEvent.change(screen.getByLabelText("Token"), { target: { value: TOKEN } });
  fireEvent.click(screen.getByRole("button", { name: "Add secret" }));

  expect(await screen.findByText("Replace old-grafana for randy.grafana.net?")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Replace old-grafana" }));

  await waitFor(() =>
    expect(create).toHaveBeenNthCalledWith(2, WORKSPACE, {
      name: "grafana",
      kind: "custom_secret",
      data: { token: TOKEN, host: "randy.grafana.net" },
      replaces: "old-grafana",
    }),
  );
});
