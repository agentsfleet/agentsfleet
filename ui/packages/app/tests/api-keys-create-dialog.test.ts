import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { EVENTS } from "../lib/analytics/events";

// ── Shared mocks ───────────────────────────────────────────────────────────

const createApiKeyActionMock = vi.fn();
const captureProductEventMock = vi.fn();

vi.mock("@/app/(dashboard)/settings/security/actions", () => ({
  listApiKeysAction: vi.fn(),
  createApiKeyAction: createApiKeyActionMock,
  revokeApiKeyAction: vi.fn(),
  deleteApiKeyAction: vi.fn(),
}));

vi.mock("@/lib/analytics/posthog", () => ({
  captureProductEvent: captureProductEventMock,
}));

// happy-dom ships a real (no-op) navigator.clipboard.writeText; defining a fresh
// object on the instance does not shadow it, so spy on the live method instead.
// Guard for environments where the API is absent before spying.
function stubClipboardWriteText() {
  if (!navigator.clipboard) {
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async () => {} },
      configurable: true,
    });
  }
  return vi.spyOn(navigator.clipboard, "writeText");
}

beforeEach(() => {
  vi.clearAllMocks();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("CreateApiKeyDialog component", () => {
  it("lets Done discard a confirmed key before transition bookkeeping finishes", async () => {
    const concurrentAction = Promise.withResolvers<void>();
    createApiKeyActionMock.mockResolvedValue({ok: true,
      data: {id: "k", key_name: "automation", key: "ak_deadbeef", created_at: "1970-01-01T00:00:00.001Z"}});
    const {user, onCreated} = await openDialog();
    // React groups concurrent async Actions; the key response can arrive first.
    React.startTransition(() => concurrentAction.promise);
    try {
      await user.type(screen.getByLabelText(/^name$/i), "automation");
      await user.click(submitButton());
      await screen.findByLabelText(/API key value/i);
      fireEvent.click(screen.getByRole("button", {name: /^done$/i}));
      await waitFor(() => expect(screen.queryByLabelText(/API key value/i)).toBeNull());
      expect(onCreated).toHaveBeenCalledOnce();
      expect(createApiKeyActionMock).toHaveBeenCalledOnce();
    } finally {await act(async () => concurrentAction.resolve());}
  });
  it("does not discard an in-flight creation when the opening control is activated again", async () => {
    const pending = Promise.withResolvers<{ok: false; error: string}>();
    createApiKeyActionMock.mockReturnValueOnce(pending.promise);
    const {user, onCreated} = await openDialog();
    await user.type(screen.getByLabelText(/^name$/i), "automation");
    const submit = submitButton();
    await user.click(submit);
    try {
      await waitFor(() => expect(within(screen.getByRole("dialog")).getByRole("button", {name: /Creating.*Create/})).toHaveProperty("disabled", true));
      fireEvent.click(screen.getByRole("button", {name: "Create API key", hidden: true}));
      expect(screen.getByRole("dialog")).toBeTruthy();
    } finally {await act(async () => pending.resolve({ok: false, error: "Creation refused"}));}
    await waitFor(() => expect(submitButton()).toHaveProperty("disabled", false));
    expect(onCreated).not.toHaveBeenCalled();
  });
  async function openDialog(onCreated = vi.fn()) {
    const { default: CreateApiKeyDialog } = await import(
      "../app/(dashboard)/settings/security/components/CreateApiKeyDialog"
    );
    // pointerEventsCheck off: Radix's scroll-lock leaves `pointer-events: none`
    // on <body> while the dialog animates; under a loaded shuffled run the check
    // can sample that window and swallow a click INSIDE the dialog content.
    // The dialog's own interactivity is what the assertions prove.
    const user = userEvent.setup({ delay: null, pointerEventsCheck: 0 });
    render(React.createElement(CreateApiKeyDialog, { onCreated } as never));
    await user.click(screen.getByRole("button", { name: /create API key/i }));
    await waitFor(() => expect(screen.getByLabelText(/^name$/i)).toBeTruthy());
    return { user, onCreated };
  }

  // Once open, the trigger stays mounted behind the dialog, so scope to the
  // dialog to disambiguate the submit button from it.
  function submitButton() {
    return within(screen.getByRole("dialog")).getByRole("button", { name: /^create API key$/i });
  }

  it("client-side rejects an invalid key name and never calls the action", async () => {
    const { user } = await openDialog();
    await user.type(screen.getByLabelText(/^name$/i), "bad name!");
    await user.click(submitButton());
    await waitFor(() => expect(screen.getByText("Enter a name of letters, numbers, hyphens and underscores")).toBeTruthy());
    expect(createApiKeyActionMock).not.toHaveBeenCalled();
  });

  it("sends a name of any length and shows the server's own sentence when it is too long", async () => {
    const refusal = "key_name must be 1-64 chars, alphanumeric + hyphen + underscore";
    createApiKeyActionMock.mockResolvedValue({ ok: false, status: 400, error: refusal, errorCode: "UZ-REQ-001" });
    const { user } = await openDialog();
    const name = "a".repeat(65);
    await user.type(screen.getByLabelText(/^name$/i), name);
    await user.click(submitButton());
    expect((await screen.findByRole("alert")).textContent).toBe(`Couldn't create the API key — ${refusal}.`);
    expect(createApiKeyActionMock).toHaveBeenCalledExactlyOnceWith({ key_name: name });
    expect((screen.getByLabelText(/^name$/i) as HTMLInputElement).value).toBe(name);
  });

  it("closes from Cancel before minting and never calls the action", async () => {
    const { user, onCreated } = await openDialog();
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByLabelText(/^name$/i)).toBeNull());
    expect(createApiKeyActionMock).not.toHaveBeenCalled();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("happy path: reveals the raw key exactly once, then discards it on close", async () => {
    createApiKeyActionMock.mockResolvedValue({
      ok: true,
      data: { id: "k", key_name: "ci-runner", key: "ak_deadbeef", created_at: "1970-01-01T00:00:00.001Z" },
    });
    const { user, onCreated } = await openDialog();
    await user.type(screen.getByLabelText(/^name$/i), "ci-runner");
    await user.click(submitButton());

    const field = await screen.findByLabelText(/API key value/i);
    expect((field as HTMLInputElement).value).toBe("ak_deadbeef");

    await user.click(screen.getByRole("button", { name: /done/i }));
    await waitFor(() => expect(screen.queryByDisplayValue("ak_deadbeef")).toBeNull());
    expect(onCreated).toHaveBeenCalled();

    expect(captureProductEventMock).toHaveBeenCalledTimes(1);
    expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.api_key_minted, { api_key_id: "k" });
    // The one-time raw key must never reach analytics.
    expect(JSON.stringify(captureProductEventMock.mock.calls)).not.toContain("ak_deadbeef");
  });

  it("name collision keeps the dialog open and reveals no key", async () => {
    // ApiError.message is user_message ?? detail (client.ts) —
    // UZ-APIKEY-005's friendly copy is its `user_message` in
    // rustd/crates/foundation/af_core/src/problem/auth.rs.
    createApiKeyActionMock.mockResolvedValue({
      ok: false,
      error: "An API key with that name already exists. Pick a different name for this tenant.",
      errorCode: "UZ-APIKEY-005",
    });
    const { user, onCreated } = await openDialog();
    await user.type(screen.getByLabelText(/^name$/i), "ci-runner");
    await user.click(submitButton());
    await waitFor(() => expect(screen.getByText(/already exists/i)).toBeTruthy());
    expect(screen.queryByLabelText(/API key value/i)).toBeNull();
    expect(onCreated).not.toHaveBeenCalled();
    expect(captureProductEventMock).not.toHaveBeenCalled();
  });

  async function reachReveal(user: ReturnType<typeof userEvent.setup>) {
    createApiKeyActionMock.mockResolvedValue({
      ok: true,
      data: { id: "k", key_name: "ci-runner", key: "ak_deadbeef", created_at: "1970-01-01T00:00:00.001Z" },
    });
    await user.type(screen.getByLabelText(/^name$/i), "ci-runner");
    await user.click(submitButton());
    await screen.findByLabelText(/API key value/i);
  }

  it("copies the raw key to the clipboard on demand", async () => {
    const writeText = stubClipboardWriteText().mockResolvedValue(undefined);
    const { user } = await openDialog();
    await reachReveal(user);
    await user.click(screen.getByRole("button", { name: /copy api key/i }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("ak_deadbeef"));
    // The "Copied" label flips after the async clipboard write resolves + a
    // re-render; await it rather than racing a synchronous getByRole — this is
    // what flaked under full-suite load.
    await waitFor(() => expect(screen.getByRole("button", { name: /^copied$/i })).toBeTruthy());
  });

  it("falls back to manual selection when the clipboard API is blocked", async () => {
    // Deterministic contract at THIS level: a rejected write never flashes
    // "Copied", and the button ends back at its idle label. The transient
    // failed-label itself lives for exactly COPY_RESET_MS and is pinned by the
    // design-system CopyButton tests under fake timers — sampling a 2s window
    // with waitFor here is the race, not the proof.
    const writeText = stubClipboardWriteText().mockRejectedValue(new Error("blocked"));
    const { user } = await openDialog();
    await reachReveal(user);
    await user.click(screen.getByRole("button", { name: /copy api key/i }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("ak_deadbeef"));
    expect(screen.queryByRole("button", { name: /^copied$/i })).toBeNull();
    expect(await screen.findByText(/Copy failed — select the key above/i)).toBeTruthy();
    await waitFor(
      () => expect(screen.getByRole("button", { name: /^copy api key$/i })).toBeTruthy(),
      { timeout: 4_000 },
    );
    // The reveal stays intact so the user can still grab the value manually.
    expect((screen.getByLabelText(/API key value/i) as HTMLInputElement).value).toBe("ak_deadbeef");
  });

  it("selects the whole key value on focus so it can be copied manually", async () => {
    const { user } = await openDialog();
    await reachReveal(user);
    const input = screen.getByLabelText(/API key value/i) as HTMLInputElement;
    const select = vi.spyOn(input, "select");
    fireEvent.focus(input);
    expect(select).toHaveBeenCalled();
  });

  it("keeps the dialog open on Escape while the one-time key is revealed", async () => {
    const { user } = await openDialog();
    await reachReveal(user);
    await user.keyboard("{Escape}");
    // The reveal must survive the Escape — the key is shown exactly once.
    expect(screen.getByLabelText(/API key value/i)).toBeTruthy();
  });

  it("keeps the dialog open on an outside click while the key is revealed", async () => {
    const { user } = await openDialog();
    await reachReveal(user);
    // Radix fires onInteractOutside on a pointerdown outside the content; the
    // overlay-lock must preventDefault so the one-time key isn't lost.
    fireEvent.pointerDown(document.body);
    fireEvent.click(document.body);
    expect(screen.getByLabelText(/API key value/i)).toBeTruthy();
  });

  it("closes on Escape before a key is minted (no overlay lock yet)", async () => {
    const { user } = await openDialog();
    await screen.findByLabelText(/^name$/i);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByLabelText(/^name$/i)).toBeNull());
  });

  it("closes on an outside click before a key is minted (no overlay lock yet)", async () => {
    await openDialog();
    await screen.findByLabelText(/^name$/i);
    // created is still null → onInteractOutside does NOT preventDefault → closes.
    fireEvent.pointerDown(document.body);
    fireEvent.click(document.body);
    await waitFor(() => expect(screen.queryByLabelText(/^name$/i)).toBeNull());
  });
});
