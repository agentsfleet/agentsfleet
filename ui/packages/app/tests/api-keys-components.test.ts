import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TooltipProvider } from "@agentsfleet/design-system";
import type { ApiKeyListResponse, ApiKeyRow } from "@/lib/api/api_keys";

// The relative-Time cells in ApiKeyList render Radix tooltips, which require a
// TooltipProvider ancestor (mounted at the dashboard layout in production).
function withTooltipProvider(node: React.ReactElement): React.ReactElement {
  return React.createElement(TooltipProvider, null, node);
}

// ── Shared mocks ───────────────────────────────────────────────────────────

const {
  listApiKeysActionMock,
  createApiKeyActionMock,
  revokeApiKeyActionMock,
  deleteApiKeyActionMock,
} = vi.hoisted(() => ({
  listApiKeysActionMock: vi.fn(),
  createApiKeyActionMock: vi.fn(),
  revokeApiKeyActionMock: vi.fn(),
  deleteApiKeyActionMock: vi.fn(),
}));

vi.mock("@/app/(dashboard)/settings/security/actions", () => ({
  listApiKeysAction: listApiKeysActionMock,
  createApiKeyAction: createApiKeyActionMock,
  revokeApiKeyAction: revokeApiKeyActionMock,
  deleteApiKeyAction: deleteApiKeyActionMock,
}));

// Alias the next/dynamic shim back to the real dialog so trigger + form mount
// synchronously instead of behind the loading skeleton.
vi.mock("@/components/domain/shared/dialogs/CreateApiKeyDialogDynamic", async () => ({
  default: (
    await vi.importActual<{ default: unknown }>(
      "@/app/(dashboard)/settings/security/components/CreateApiKeyDialog",
    )
  ).default,
}));

import ApiKeyList from "@/app/(dashboard)/settings/security/components/ApiKeyList";
import ApiKeysView from "@/app/(dashboard)/settings/security/components/ApiKeysView";

const ACTIVE: ApiKeyRow = {
  id: "0190aaaa-aaaa-7aaa-aaaa-aaaaaaaaaaaa",
  key_name: "ci-runner",
  display_suffix: null,
  active: true,
  created_at: "2024-05-18T02:40:00Z",
  revoked_at: null,
};
const REVOKED: ApiKeyRow = {
  id: "0190bbbb-bbbb-7bbb-bbbb-bbbbbbbbbbbb",
  key_name: "old-zapier",
  display_suffix: null,
  active: false,
  created_at: "2024-05-06T12:53:20Z",
  revoked_at: "2024-05-16T22:53:20Z",
};

function listResponse(items: ApiKeyRow[], total = items.length): ApiKeyListResponse {
  return { items, total, next_cursor: null };
}

function renderList(initial: ApiKeyListResponse) {
  return render(withTooltipProvider(React.createElement(ApiKeyList, { initial })));
}

async function confirmRowAction(
  user: ReturnType<typeof userEvent.setup>,
  actionLabel: RegExp,
  confirmLabel: RegExp,
  expectedDialogCopy?: string,
) {
  await user.click(screen.getByLabelText(actionLabel));
  const dialog = await screen.findByRole("alertdialog");
  if (expectedDialogCopy) expect(dialog.textContent).toContain(expectedDialogCopy);
  await user.click(within(dialog).getByRole("button", { name: confirmLabel }));
}

beforeEach(() => {
  vi.clearAllMocks();
  listApiKeysActionMock.mockResolvedValue({ ok: true, data: listResponse([ACTIVE, REVOKED]) });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

// ── ApiKeyList ───────────────────────────────────────────────────────────

describe("ApiKeyList component", () => {
  it("shows only the empty state when there are no keys", () => {
    renderList(listResponse([]));
    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.getByText(/Create one when you need to connect a tool/i)).toBeTruthy();
  });

  it("keeps a revoked key readable when its revocation timestamp is unavailable", () => {
    renderList(listResponse([{ ...REVOKED, revoked_at: null }]));
    const row = screen.getByRole("listitem");
    expect(row.textContent).toContain("Revoked");
    expect(row.querySelectorAll("time")).toHaveLength(1);
    expect(screen.getByLabelText(/Delete API key old-zapier/i)).toBeTruthy();
  });

  it("keeps an uncertain revoke open and reconciles the server list", async () => {
    revokeApiKeyActionMock.mockRejectedValue(new Error("Response lost"));
    listApiKeysActionMock.mockResolvedValue({ ok: true, data: listResponse([ACTIVE]) });
    const user = userEvent.setup();
    renderList(listResponse([ACTIVE]));
    await confirmRowAction(user, /Revoke API key ci-runner/i, /^Revoke key$/i);
    await waitFor(() =>
      expect(screen.getByRole("alertdialog").textContent).toContain("The key change could not be confirmed"),
    );
    expect(listApiKeysActionMock).toHaveBeenCalled();
  });

  it("the icon action buttons disable while a mutation is in flight (disabled-while-pending preserved)", async () => {
    let resolveRevoke!: (v: unknown) => void;
    revokeApiKeyActionMock.mockReturnValue(new Promise((r) => { resolveRevoke = r; }));
    listApiKeysActionMock.mockResolvedValue({ ok: true, data: listResponse([REVOKED]) });
    const user = userEvent.setup();
    renderList(listResponse([ACTIVE]));

    await confirmRowAction(user, /Revoke API key ci-runner/i, /^Revoke key$/i);

    await waitFor(() => expect(revokeApiKeyActionMock).toHaveBeenCalled());
    await waitFor(() =>
      expect(screen.getByLabelText(/Revoke API key ci-runner/i).hasAttribute("disabled")).toBe(true),
    );

    resolveRevoke({ ok: true, data: { id: ACTIVE.id, active: false, revoked_at: "1970-01-01T00:00:00.001Z" } });
    await waitFor(() => expect(screen.getByLabelText(/Delete API key old-zapier/i)).toBeTruthy());
  });

  it.each([
    {
      label: "revoke happy path confirms, calls revoke, and re-fetches",
      row: ACTIVE,
      actionLabel: /Revoke API key ci-runner/i,
      confirmLabel: /^Revoke key$/i,
      dialogCopy: `Tools using “${ACTIVE.key_name}” will lose access`,
      setup: () => {
        revokeApiKeyActionMock.mockResolvedValue({
          ok: true,
          data: { id: ACTIVE.id, active: false, revoked_at: "1970-01-01T00:00:00.001Z" },
        });
      },
      assert: async () => {
        await waitFor(() => expect(revokeApiKeyActionMock).toHaveBeenCalledWith(ACTIVE.id));
        await waitFor(() => expect(listApiKeysActionMock).toHaveBeenCalled());
      },
    },
    {
      label: "revoke race surfaces already-revoked error and still re-fetches",
      row: ACTIVE,
      actionLabel: /Revoke API key ci-runner/i,
      confirmLabel: /^Revoke key$/i,
      dialogCopy: undefined,
      setup: () => {
        revokeApiKeyActionMock.mockResolvedValue({
          ok: false,
          error: "already revoked",
          errorCode: "UZ-APIKEY-006",
        });
      },
      assert: async () => {
        await waitFor(() => expect(screen.getByText(/already revoked/i)).toBeTruthy());
        await waitFor(() => expect(listApiKeysActionMock).toHaveBeenCalled());
      },
    },
    {
      label: "successful revoke whose post-mutation re-fetch fails keeps existing rows",
      row: ACTIVE,
      actionLabel: /Revoke API key ci-runner/i,
      confirmLabel: /^Revoke key$/i,
      dialogCopy: undefined,
      setup: () => {
        revokeApiKeyActionMock.mockResolvedValue({
          ok: true,
          data: { id: ACTIVE.id, active: false, revoked_at: "1970-01-01T00:00:00.001Z" },
        });
        listApiKeysActionMock.mockResolvedValueOnce({
          ok: false,
          error: "refetch failed",
          errorCode: "UZ-INTERNAL-003",
        });
      },
      assert: async () => {
        await waitFor(() => expect(revokeApiKeyActionMock).toHaveBeenCalledWith(ACTIVE.id));
        await waitFor(() => expect(screen.getByText("ci-runner")).toBeTruthy());
      },
    },
    {
      label: "delete happy path on revoked row calls delete and re-fetches",
      row: REVOKED,
      actionLabel: /Delete API key old-zapier/i,
      confirmLabel: /^delete$/i,
      dialogCopy: `revoked key “${REVOKED.key_name}”`,
      setup: () => {
        deleteApiKeyActionMock.mockResolvedValue({ ok: true, data: undefined });
      },
      assert: async () => {
        await waitFor(() => expect(deleteApiKeyActionMock).toHaveBeenCalledWith(REVOKED.id));
        await waitFor(() => expect(listApiKeysActionMock).toHaveBeenCalled());
      },
    },
    {
      label: "delete race (key still active) surfaces must-revoke-first and re-fetches",
      row: REVOKED,
      actionLabel: /Delete API key old-zapier/i,
      confirmLabel: /^delete$/i,
      dialogCopy: undefined,
      setup: () => {
        deleteApiKeyActionMock.mockResolvedValue({
          ok: false,
          error: "Revoke this key before deleting it. Revoke it first, then delete the revoked key.",
          errorCode: "UZ-APIKEY-008",
        });
      },
      assert: async () => {
        await waitFor(() => expect(screen.getByText(/Revoke this key before deleting it/i)).toBeTruthy());
        await waitFor(() => expect(listApiKeysActionMock).toHaveBeenCalled());
      },
    },
  ])("$label", async ({ row, actionLabel, confirmLabel, dialogCopy, setup, assert }) => {
    setup();
    const user = userEvent.setup();
    renderList(listResponse([row]));
    await confirmRowAction(user, actionLabel, confirmLabel, dialogCopy);
    await assert();
  });

  it("a failed reload after a create says so and keeps the list", async () => {
    const handle = React.createRef<{ refresh: () => void }>();
    render(withTooltipProvider(React.createElement(ApiKeyList, { initial: listResponse([ACTIVE]), ref: handle })));
    listApiKeysActionMock.mockResolvedValueOnce({ ok: false, error: "boom", errorCode: "UZ-INTERNAL-003" });

    React.startTransition(() => handle.current?.refresh());
    await screen.findByText(/couldn't load api keys/i);
    expect(listApiKeysActionMock).toHaveBeenCalledWith("-created_at");
    expect(screen.getByText("ci-runner")).toBeTruthy();
  });

  it("re-fetches the list after a key is minted and the reveal is closed", async () => {
    const user = userEvent.setup();
    render(
      withTooltipProvider(
        React.createElement(ApiKeysView, {
          initial: listResponse([ACTIVE]),
          operatorOnly: false,
        }),
      ),
    );
    createApiKeyActionMock.mockResolvedValue({
      ok: true,
      data: { id: "k", key_name: "ci-runner", key: "ak_new", created_at: "1970-01-01T00:00:00.001Z" },
    });
    await user.click(screen.getByRole("button", { name: /create API key/i }));
    await user.type(screen.getByLabelText(/^name$/i), "ci-runner");
    // Once open, scope to the dialog to disambiguate the submit from the
    // still-mounted trigger.
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: /^create API key$/i }));
    await screen.findByLabelText(/API key value/i);
    const before = listApiKeysActionMock.mock.calls.length;
    await user.click(screen.getByRole("button", { name: /done/i }));
    await waitFor(() => expect(listApiKeysActionMock).toHaveBeenCalledWith("-created_at"));
    expect(listApiKeysActionMock.mock.calls.length).toBeGreaterThan(before);
  });

  it("dismissing the revoke confirm without confirming clears the pending target", async () => {
    const user = userEvent.setup();
    renderList(listResponse([ACTIVE, REVOKED]));
    await user.click(screen.getByRole("button", { name: /revoke api key ci-runner/i }));
    await screen.findByRole("alertdialog");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(revokeApiKeyActionMock).not.toHaveBeenCalled();
  });
});
