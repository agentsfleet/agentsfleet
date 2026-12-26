import React from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const { replace, create, refresh, analytics } = vi.hoisted(() => ({
  replace: vi.fn(),
  create: vi.fn(),
  refresh: vi.fn(),
  analytics: vi.fn(),
}));
vi.mock("next/navigation", () => ({ useRouter: () => ({ refresh }) }));
vi.mock("../actions", () => ({ replaceSecretAction: replace, createSecretAction: create }));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: analytics }));
import EditSecretDialog from "./EditSecretDialog";

const WORKSPACE = "ws_edit_test";
const NAME = "fly";
const TOKEN = "replacement-test-value";
const SAVE = "Replace value";

function dialog(onOpenChange = vi.fn(), extra?: { initialHost?: string; initialShape?: "token" | "basic" | "headers" }) {
  return render(
    <EditSecretDialog
      workspaceId={WORKSPACE}
      name={NAME}
      initialHost="api.fly.io"
      open
      onOpenChange={onOpenChange}
      {...extra}
    />,
  );
}

function enterToken(value = TOKEN, host?: string) {
  if (host !== undefined) {
    fireEvent.change(screen.getByLabelText("Sends to"), { target: { value: host } });
  }
  fireEvent.change(screen.getByLabelText("Token"), { target: { value } });
}

const submit = () => fireEvent.click(screen.getByRole("button", { name: SAVE }));
beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

it("replaces a secret under a locked name without renaming it", async () => {
  const existing = "my-key";
  replace.mockResolvedValue({ ok: true, data: { name: existing } });
  render(<EditSecretDialog workspaceId={WORKSPACE} name={existing} initialHost="api.example.com" open onOpenChange={vi.fn()} />);
  enterToken();
  submit();
  await waitFor(() => expect(replace).toHaveBeenCalledWith(WORKSPACE, existing, { token: TOKEN, host: "api.example.com" }));
  expect(create).not.toHaveBeenCalled();
});

it("replaces through the existing update action with a locked name, masked token, and Sends to host", async () => {
  replace.mockResolvedValue({ ok: true, data: { name: NAME } });
  const close = vi.fn();
  dialog(close, { initialHost: "api.fly.io", initialShape: "token" });
  expect(screen.getByText(/Secret values are hidden after saving/)).toBeTruthy();
  expect(screen.getByLabelText("Name").getAttribute("readonly")).not.toBeNull();
  expect(screen.queryByRole("textbox", { name: /JSON/ })).toBeNull();
  enterToken(TOKEN);
  expect(screen.getByLabelText("Token").getAttribute("type")).toBe("password");
  expect(document.body.textContent).not.toContain(TOKEN);
  submit();
  await waitFor(() => expect(replace).toHaveBeenCalledWith(WORKSPACE, NAME, { token: TOKEN, host: "api.fly.io" }));
  await waitFor(() => expect(close).toHaveBeenCalledWith(false));
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(create).not.toHaveBeenCalled();
  expect(analytics).not.toHaveBeenCalled();
});

it("validates required values and duplicate custom header names without writing", async () => {
  dialog();
  submit();
  expect(await screen.findByText("Token is required")).toBeTruthy();

  fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
  fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "X-Api-Key" } });
  fireEvent.change(screen.getByLabelText("Header 1 value"), { target: { value: "v1" } });
  fireEvent.click(screen.getByRole("button", { name: /Add header/ }));
  fireEvent.change(screen.getByLabelText("Header 2 name"), { target: { value: "x-api-key" } });
  fireEvent.change(screen.getByLabelText("Header 2 value"), { target: { value: "v2" } });
  submit();
  expect(await screen.findByText("Duplicate header name")).toBeTruthy();
  expect(replace).not.toHaveBeenCalled();
});

it.each([403, 404, 409, 503])("keeps replacement fields for correction when saving is refused (%i)", async (status) => {
  replace.mockResolvedValue({ ok: false, error: "Secret update refused", status });
  const close = vi.fn();
  dialog(close);
  enterToken();
  submit();
  expect(await screen.findByText(/Secret update refused/)).toBeTruthy();
  expect(screen.getByLabelText("Token").getAttribute("type")).toBe("password");
  expect(screen.getByLabelText("Token")).toHaveProperty("value", TOKEN);
  expect(close).not.toHaveBeenCalled();
  expect(refresh).not.toHaveBeenCalled();
});

it("preserves input and allows retry after an uncertain save", async () => {
  replace.mockRejectedValueOnce(new Error("Network unavailable")).mockResolvedValueOnce({ ok: true, data: { name: NAME } });
  dialog();
  enterToken();
  submit();
  expect(await screen.findByText(/Check Manage secrets before trying again/)).toBeTruthy();
  expect(screen.getByLabelText("Token")).toHaveProperty("value", TOKEN);
  await waitFor(() => expect(screen.getByRole("button", { name: SAVE })).toHaveProperty("disabled", false));
  submit();
  await waitFor(() => expect(replace).toHaveBeenCalledTimes(2));
});

it("blocks Escape and close while saving, then clears entered values on reopen", async () => {
  const pending = Promise.withResolvers<{ ok: true; data: { name: string } }>();
  replace.mockReturnValue(pending.promise);
  const close = vi.fn();
  const view = dialog(close);
  enterToken();
  submit();
  await waitFor(() => expect(screen.getByRole("button", { name: SAVE })).toHaveProperty("disabled", true));
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
  expect(close).not.toHaveBeenCalled();
  await act(async () => pending.resolve({ ok: true, data: { name: NAME } }));
  view.rerender(<EditSecretDialog workspaceId={WORKSPACE} name={NAME} open={false} onOpenChange={close} />);
  view.rerender(<EditSecretDialog workspaceId={WORKSPACE} name={NAME} open onOpenChange={close} />);
  expect(screen.getByLabelText("Token")).toHaveProperty("value", "");
});

it("cancels without writing and discards replacement fields when reopened", () => {
  const close = vi.fn();
  const view = dialog(close);
  enterToken();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(close).toHaveBeenCalledWith(false);
  expect(replace).not.toHaveBeenCalled();
  view.rerender(<EditSecretDialog workspaceId={WORKSPACE} name={NAME} open={false} onOpenChange={close} />);
  view.rerender(<EditSecretDialog workspaceId={WORKSPACE} name={NAME} open onOpenChange={close} />);
  expect(screen.getByLabelText("Token")).toHaveProperty("value", "");
});
