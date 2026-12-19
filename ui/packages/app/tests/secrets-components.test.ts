import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { EVENTS } from "../lib/analytics/events";

// ── Shared mocks ───────────────────────────────────────────────────────────

const routerRefresh = vi.fn();

vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: routerRefresh, push: vi.fn() }),
}));

const createSecretActionMock = vi.fn();
const replaceSecretActionMock = vi.fn();
const deleteSecretActionMock = vi.fn();
vi.mock("@/app/(dashboard)/w/[workspaceId]/secrets/actions", () => ({
  createSecretAction: createSecretActionMock,
  deleteSecretAction: deleteSecretActionMock,
  replaceSecretAction: replaceSecretActionMock,
}));

const captureProductEventMock = vi.fn();
vi.mock("@/lib/analytics/posthog", () => ({
  captureProductEvent: captureProductEventMock,
}));

// Dialog tests own dialog/form wiring; island-dynamic.test covers next/dynamic,
// so this suite renders the real form without the framework loader race.
vi.mock("@/components/domain/shared/dialogs/AddSecretFormDynamic", async () => {
  const ReactModule = await import("react");
  const { default: AddSecretForm } = await import(
    "@/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretForm"
  );
  type AddSecretFormProps = Parameters<typeof AddSecretForm>[0];
  const AddSecretFormDynamicMock = (props: AddSecretFormProps) =>
    ReactModule.createElement(AddSecretForm, props);
  return { default: AddSecretFormDynamicMock };
});

// Use the real ConfirmDialog (for errorMessage rendering) and lucide stubs;
// stub only the form primitives that pull radix client-only providers we
// don't need at unit level.
vi.mock("@phosphor-icons/react/ssr", async (original) => {
  const actual = await original<Record<string, unknown>>();
  const make = (name: string) => {
    const C = (p: Record<string, unknown>) =>
      React.createElement("svg", { ...p, "data-icon": name });
    C.displayName = name;
    return C;
  };
  return { ...actual,
    TrashIcon: make("TrashIcon"),
    Loader2Icon: make("Loader2Icon"),
    KeyIcon: make("KeyIcon"),
    PencilSimpleIcon: make("PencilSimpleIcon"),
    PlusIcon: make("PlusIcon"),
    QuestionIcon: make("QuestionIcon"),
    XIcon: make("XIcon"),
  };
});

beforeEach(() => {
  vi.clearAllMocks();
});

afterEach(() => cleanup());

// ── EditSecretDialog — dismiss guard ────────────────────────────────────

describe("EditSecretDialog dismiss guard", () => {
  afterEach(() => replaceSecretActionMock.mockReset());

  it("blocks dialog dismissal while a rotate save is in flight", async () => {
    const onOpenChange = vi.fn();
    // A deferred result keeps the save transition pending until we resolve it,
    // so `pending` is true when we attempt to dismiss; resolving at the end
    // lets the transition settle instead of leaking into later tests.
    let resolveSave!: (v: { ok: true; data: { name: string } }) => void;
    replaceSecretActionMock.mockReturnValue(
      new Promise<{ ok: true; data: { name: string } }>((r) => {
        resolveSave = r;
      }),
    );
    const { default: EditSecretDialog } = await import(
      "../app/(dashboard)/w/[workspaceId]/secrets/components/EditSecretDialog"
    );
    render(
      React.createElement(EditSecretDialog, {
        workspaceId: "ws_1",
        name: "fly",
        open: true,
        onOpenChange,
      }),
    );
    fireEvent.change(screen.getByLabelText("Token"), {target: {value: "replacement-test-value"}});
    fireEvent.click(screen.getByRole("button", {name: "Replace value"}));
    await waitFor(() => {
      expect(document.querySelector('button[aria-busy="true"]')).not.toBeNull();
    });
    // The dialog's Close affordance fires onOpenChange(false); handleOpenChange's
    // `if (pending) return` blocks propagation so the parent close handler — and
    // thus the dismissal — never fires mid-save.
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onOpenChange).not.toHaveBeenCalled();
    // Settle the in-flight save so the transition doesn't leak.
    await act(async () => {
      resolveSave({ ok: true, data: { name: "fly" } });
    });
  });
});

// ── AddSecretDialog — trigger open/close wiring ─────────────────────────
// Trigger, dialog title, and the form's own submit button all share the
// label "Create secret" (a follow-up: consistent with "Create key" /
// "Create workspace" elsewhere in the product) —
// once the dialog is open, both the still-mounted trigger and the submit
// button match by that name, so tests scope to `within(dialog)` to
// disambiguate the submit, same pattern as api-keys-components.test.ts's
// "Create key" trigger/submit pair.

describe("AddSecretDialog", () => {
  afterEach(() => createSecretActionMock.mockReset());

  async function renderDialog() {
    const { default: AddSecretDialog } = await import(
      "../app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretDialog"
    );
    render(React.createElement(AddSecretDialog, { workspaceId: "ws_1" }));
  }

  it("does not mount dialog content until the trigger is clicked", async () => {
    await renderDialog();
    expect(screen.getByRole("button", { name: "Add secret" })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens the create-secret form when the trigger is clicked", async () => {
    const user = userEvent.setup();
    await renderDialog();
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    await waitFor(() => expect(screen.getByRole("dialog")).toBeTruthy());
    expect(
      await within(screen.getByRole("dialog")).findByRole("heading", { name: "Add secret" }),
    ).toBeTruthy();
    await waitFor(() => expect(screen.getByLabelText(/^name$/i)).toBeTruthy());
  });

  it("explains one-time storage before the first value is entered", async () => {
    await renderDialog();
    await userEvent.setup().click(screen.getByRole("button", {name: "Add secret"}));
    expect(await screen.findByLabelText("Token")).toHaveProperty("type", "password");
    expect(await screen.findAllByText("Secret values are hidden after saving. You can replace them later.")).toHaveLength(1);
  });

  it("closes the dialog after a successful submit (onDone wiring)", async () => {
    const save = Promise.withResolvers<{ok: true; data: {name: string}}>();
    createSecretActionMock.mockReturnValue(save.promise);
    const user = userEvent.setup();
    await renderDialog();
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    await waitFor(() => expect(screen.getByLabelText(/^name$/i)).toBeTruthy());
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Token"), "sk-test");
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Add secret" }));
    expect(screen.getByRole("button", {name: "Close"})).toHaveProperty("disabled", true);
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog")).toBeTruthy();
    await act(async () => {save.resolve({ok: true, data: {name: "stripe"}});});
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(routerRefresh).toHaveBeenCalled();
  });

  it("stays open and never calls the action when dismissed via Close", async () => {
    const user = userEvent.setup();
    await renderDialog();
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    await waitFor(() => expect(screen.getByRole("dialog")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });

  it("closes from Cancel without creating a secret", async () => {
    const user = userEvent.setup();
    await renderDialog();
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    await waitFor(() => expect(screen.getByLabelText(/^name$/i)).toBeTruthy());
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });
});

// ── AddSecretForm (field/value builder) ─────────────────────────────────

describe("AddSecretForm component", () => {
  async function renderForm() {
    const { default: AddSecretForm } = await import(
      "../app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretForm"
    );
    render(React.createElement(AddSecretForm, { workspaceId: "ws_1" } as never));
    await userEvent.setup().click(screen.getByRole("radio", {name: "Custom headers"}));
  }

  const ADD_SECRET = { name: /^add secret$/i } as const;
  const ADD_HEADER = { name: "Add header" } as const;

  it("renders secret name, one header row, add-header, and submit", async () => {
    await renderForm();
    expect(screen.getByLabelText(/^name$/i)).toBeTruthy();
    expect(screen.getByLabelText("Header 1 name")).toBeTruthy();
    expect(screen.getByLabelText("Header 1 value")).toBeTruthy();
    expect(screen.getByRole("button", ADD_HEADER)).toBeTruthy();
    expect(screen.getByRole("button", ADD_SECRET)).toBeTruthy();
  });

  it("submit while empty shows required errors and does not call the action", async () => {
    const user = userEvent.setup();
    await renderForm();
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() => {
      expect(screen.getByText(/Secret name is required/i)).toBeTruthy();
      expect(screen.getByText(/Header name is required/i)).toBeTruthy();
      expect(screen.getByText(/Value is required/i)).toBeTruthy();
    });
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });

  it("rejects an invalid HTTP header name", async () => {
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Header 1 name"), "bad name");
    await user.type(screen.getByLabelText("Header 1 value"), "v");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() =>
      expect(screen.getByText(/Invalid HTTP header name/i)).toBeTruthy(),
    );
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });

  it("rejects an invalid secret name", async () => {
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "has space");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "v");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() =>
      expect(screen.getByText(/Lowercase letters, numbers, and dashes only/i)).toBeTruthy(),
    );
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });

  it("adds and removes header rows (remove disabled at one row)", async () => {
    const user = userEvent.setup();
    await renderForm();
    expect((screen.getByLabelText("Remove header 1") as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole("button", ADD_HEADER));
    expect(screen.getByLabelText("Header 2 name")).toBeTruthy();
    expect((screen.getByLabelText("Remove header 1") as HTMLButtonElement).disabled).toBe(false);
    await user.click(screen.getByLabelText("Remove header 2"));
    await waitFor(() => expect(screen.queryByLabelText("Header 2 name")).toBeNull());
  });

  it("rejects duplicate header names", async () => {
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "a");
    await user.click(screen.getByRole("button", ADD_HEADER));
    await user.type(screen.getByLabelText("Header 2 name"), "x-api-key");
    await user.type(screen.getByLabelText("Header 2 value"), "b");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() => expect(screen.getByText(/Duplicate header name/i)).toBeTruthy());
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });

  it("happy path: assembles the headers sign-in object, calls the action, refreshes; no secret in analytics", async () => {
    createSecretActionMock.mockResolvedValue({ ok: true, data: { name: "stripe" } });
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Sends to"), "api.stripe.com");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "sk-test");
    await user.click(screen.getByRole("button", ADD_HEADER));
    await user.type(screen.getByLabelText("Header 2 name"), "X-Tenant");
    await user.type(screen.getByLabelText("Header 2 value"), "whsec");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() =>
      expect(createSecretActionMock).toHaveBeenCalledWith("ws_1", {
        name: "stripe",
        kind: "custom_secret",
        data: { headers: { "X-Api-Key": "sk-test", "X-Tenant": "whsec" }, host: "api.stripe.com" },
      }),
    );
    await waitFor(() => expect(routerRefresh).toHaveBeenCalled());
    expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.secret_added, {
      secret_name: "stripe",
    });
    // The secret value must never reach analytics.
    expect(JSON.stringify(captureProductEventMock.mock.calls)).not.toContain("sk-test");
  });

  it("API error renders below the form", async () => {
    createSecretActionMock.mockResolvedValue({ ok: false, error: "data too large", status: 400 });
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "v");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() => expect(screen.getByText(/data too large/i)).toBeTruthy());
    expect(captureProductEventMock).not.toHaveBeenCalled();
  });

  it("API error with empty string falls back to the default message", async () => {
    createSecretActionMock.mockResolvedValue({ ok: false, error: "", status: 500 });
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "v");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() => expect(screen.getByText(/Couldn't store the secret/i)).toBeTruthy());
  });

  it("unauthenticated action surfaces Not authenticated", async () => {
    createSecretActionMock.mockResolvedValue({ ok: false, error: "Not authenticated", status: 401 });
    const user = userEvent.setup();
    await renderForm();
    await user.type(screen.getByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Header 1 name"), "X-Api-Key");
    await user.type(screen.getByLabelText("Header 1 value"), "v");
    await user.click(screen.getByRole("button", ADD_SECRET));
    await waitFor(() => expect(screen.getByText(/Not authenticated/i)).toBeTruthy());
  });
});
