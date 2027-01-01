import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TooltipProvider } from "@agentsfleet/design-system";
import { type Secret } from "@/lib/api/secrets";
import { SECRET_KIND } from "@/lib/api/secrets-types";

// next/navigation + the server action module are the only runtime deps
// SecretsList reaches for; the dynamic edit island renders null while
// closed (open is parent-driven), so no stub is needed for them.
const { refreshMock, deleteSecretActionMock } = vi.hoisted(() => ({
  refreshMock: vi.fn(),
  deleteSecretActionMock: vi.fn(),
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: refreshMock, push: vi.fn() }),
}));
vi.mock("../actions", () => ({
  createSecretAction: vi.fn(),
  deleteSecretAction: deleteSecretActionMock,
  replaceSecretAction: vi.fn(),
}));

import SecretsList from "./SecretsList";
import { SecretActions } from "./secret-row-cells";
import {
  DELETE_CONNECTION_CONFIRM,
  DELETE_SECRET_CONFIRM,
  DELETE_SECRET_DESCRIPTION,
  deleteConnectionDescription,
} from "../copy";

// A fixed, far-past instant keeps the relative label stable ("… ago", never
// flipping to "in …") and the absolute tooltip deterministic per runtime tz.
const CREATED_AT = "2020-01-15T10:30:00Z";

function providerSecret(created_at: string): Secret {
  return { kind: SECRET_KIND.provider_key, name: "openai", provider: "openai", created_at };
}

// The wrapper stands in for a real ancestor: the root layout mounts the app's
// one TooltipProvider, which the Created cell's relative `Time` reads from.
function renderList(
  secrets: Secret[],
  connections?: Record<string, string>,
  protectedSecretName?: string | null,
) {
  return render(
    React.createElement(SecretsList, {
      workspaceId: "ws_1",
      secrets,
      connections,
      ...(protectedSecretName === undefined ? {} : { protectedSecretName }),
    }),
    { wrapper: TooltipProvider },
  );
}

afterEach(() => {
  cleanup();
  refreshMock.mockReset();
  deleteSecretActionMock.mockReset();
});

const SECOND_SECRET = "anthropic";

function twoSecrets(): Secret[] {
  return [
    providerSecret(CREATED_AT),
    { kind: SECRET_KIND.provider_key, name: SECOND_SECRET, provider: "anthropic", created_at: CREATED_AT },
  ];
}

/** Click the row's delete, then confirm in the alert dialog. */
async function confirmDelete(name: string) {
  fireEvent.click(screen.getByRole("button", {name: `Manage ${name}`}));
    fireEvent.click(screen.getByRole("button", {name: "Delete secret"}));
  const dialog = await screen.findByRole("alertdialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
}

describe("SecretsList — optimistic delete", () => {
  it("a secret row leaves on confirm and returns on failure", async () => {
    let settle: (result: { ok: false; error: string; status: number }) => void = () => {};
    deleteSecretActionMock.mockReturnValueOnce(
      new Promise((resolve) => {
        settle = resolve;
      }),
    );
    renderList(twoSecrets());
    expect(screen.getByText("openai")).toBeTruthy();

    await confirmDelete("openai");

    // Gone before the server has answered.
    await waitFor(() => expect(screen.queryByText("openai")).toBeNull());
    expect(screen.getByText(SECOND_SECRET)).toBeTruthy();
    expect(deleteSecretActionMock).toHaveBeenCalledWith("ws_1", "openai");

    settle({ ok: false, error: "vault unavailable", status: 503 });

    // The failure ends the transition: the row is back, the error is beside
    // it, and — a 503 leaves the outcome unknown, the vault may have deleted
    // the row before its gateway gave up — the list re-reads the server.
    await waitFor(() => expect(screen.getByText("openai")).toBeTruthy());
    expect(screen.getByRole("alertdialog").textContent).toMatch(/vault unavailable/);
    expect(refreshMock).toHaveBeenCalledTimes(1);
  });

  it("a refusal the server made restores the row without a read", async () => {
    deleteSecretActionMock.mockResolvedValueOnce({
      ok: false,
      error: "the fleet still references it",
      status: 409,
    });
    renderList(twoSecrets());

    await confirmDelete("openai");

    // A 409 is the server's word that nothing changed: the transition's end
    // restores the row, and a read would only restate what is already shown.
    await waitFor(() =>
      expect(screen.getByRole("alertdialog").textContent).toMatch(/still references it/),
    );
    await waitFor(() => expect(screen.getByText("openai")).toBeTruthy());
    expect(refreshMock).not.toHaveBeenCalled();
  });

  it("the dialog holds its buttons disabled until the delete settles", async () => {
    let settle: (result: { ok: true; data: undefined }) => void = () => {};
    deleteSecretActionMock.mockReturnValueOnce(
      new Promise((resolve) => {
        settle = resolve;
      }),
    );
    renderList(twoSecrets());

    await confirmDelete("openai");

    // In flight: both buttons disabled, the confirm reads Working…, and a
    // second click sends nothing.
    const dialog = screen.getByRole("alertdialog");
    const working = await within(dialog).findByRole("button", { name: "Working…" });
    expect(working.hasAttribute("disabled")).toBe(true);
    expect(within(dialog).getByRole("button", { name: "Cancel" }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(working);
    expect(deleteSecretActionMock).toHaveBeenCalledTimes(1);

    settle({ ok: true, data: undefined });

    await waitFor(() => expect(refreshMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  });

  it("deleting the last secret keeps the table shell until the server confirms", async () => {
    let settle: (result: { ok: false; error: string; status: number }) => void = () => {};
    deleteSecretActionMock.mockReturnValueOnce(
      new Promise((resolve) => {
        settle = resolve;
      }),
    );
    renderList([providerSecret(CREATED_AT)]);

    await confirmDelete("openai");

    // The row is gone from view, but "no secrets" is the server's claim to make.
    await waitFor(() => expect(screen.queryByText("openai")).toBeNull());
    expect(screen.getByRole("table", {hidden: true})).toBeTruthy();

    // Settled before the test ends: an async transition left pending would
    // hold React's action scope open for every test that follows.
    settle({ ok: false, error: "vault unavailable", status: 503 });
    await waitFor(() => expect(screen.getByText("openai")).toBeTruthy());
  });
});

describe("the approved secret rows", () => {
  it("shows type and hidden value without guessing access", () => {
    renderList([providerSecret(CREATED_AT)]);
    expect(screen.getByText("OpenAI key")).toBeTruthy();
    expect(screen.getByText("Hidden")).toBeTruthy();
    expect(screen.getByText("Access details unavailable")).toBeTruthy();
  });

  it("unavailable_projection_never_becomes_zero: restricted fleets, empty unrestricted, and unavailable for anything else", async () => {
    const fleet = (index: number) => ({id: `fleet-${index}`, name: `Fleet ${index}`});
    const withRestrictions = (name: string, restricted_fleets: unknown): Secret => ({...providerSecret(CREATED_AT), name, restricted_fleets} as Secret);
    renderList([
      withRestrictions("two", [fleet(1), fleet(2)]), withRestrictions("four", [fleet(1), fleet(2), fleet(3), fleet(4)]),
      withRestrictions("none", []), withRestrictions("absent", undefined), withRestrictions("malformed", [{id: "fleet-1"}]),
      withRestrictions("blank", [{id: "fleet-1", name: ""}]), withRestrictions("scalar", "everyone"),
    ]);
    const cell = (name: string) => within(screen.getByText(name).closest("tr") as HTMLElement);
    expect(cell("two").getByText("All except Fleet 1, Fleet 2")).toBeTruthy();
    expect(cell("four").getByText("All except Fleet 1, Fleet 2 +2 more")).toBeTruthy();
    expect(cell("none").getByText("All fleets")).toBeTruthy();
    for (const name of ["absent", "malformed", "blank", "scalar"]) expect(cell(name).getByText("Access details unavailable")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", {name: "Manage four"}));
    expect(screen.getByText(/Restricted on Fleet 1, Fleet 2, Fleet 3, Fleet 4\. Available to all other fleets\./)).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByRole("button", {name: "Manage none"}));
    expect(screen.getByText(/Available to all fleets in this workspace\./)).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByRole("button", {name: "Manage absent"}));
    expect(screen.getByText(/Fleet access details are not available here\./)).toBeTruthy();
  });

  it("keeps the complete long reference readable in its row and delete confirmation", async () => {
    const name = "billing-warehouse-replica-read-only-credentials-for-the-nightly-export";
    renderList([{...providerSecret(CREATED_AT), name}]);
    expect(screen.getByText(name).className).toContain("wrap-anywhere");
    expect(screen.getByRole("button", {name: `Manage ${name}`})).toBeTruthy();
    expect(screen.queryByRole("button", {name: /Rename secret/})).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: `Manage ${name}`}));
    fireEvent.click(screen.getByRole("button", {name: "Delete secret"}));
    const dialog = await screen.findByRole("alertdialog");
    const target = within(dialog).getByText(`“${name}”`, {exact: true});
    expect(dialog.getAttribute("aria-describedby")?.split(/\s+/)).toContain(target.closest("p")?.id);
    expect(within(dialog).getByRole("heading", {name: "Delete secret?"})).toBeTruthy();
    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });
});

describe("SecretsList — deleting a connection's secret", () => {
  const GRANT = "github";
  const CONNECTION = "GitHub";

  function grantSecret(name: string): Secret {
    return { kind: SECRET_KIND.custom_secret, name, created_at: CREATED_AT };
  }

  async function openDelete(name: string) {
    fireEvent.click(screen.getByRole("button", {name: `Manage ${name}`}));
    fireEvent.click(screen.getByRole("button", {name: "Delete secret"}));
    return screen.findByRole("alertdialog");
  }

  it("names the connection and disconnects on confirm", async () => {
    deleteSecretActionMock.mockResolvedValueOnce({ ok: true });
    renderList([grantSecret(GRANT)], { [GRANT]: CONNECTION });

    const dialog = await openDelete(GRANT);
    expect(within(dialog).getByText(deleteConnectionDescription(CONNECTION))).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: DELETE_CONNECTION_CONFIRM }));

    await waitFor(() => expect(deleteSecretActionMock).toHaveBeenCalledWith("ws_1", GRANT));
  });

  it("keeps the plain warning for a secret no connection holds", async () => {
    renderList([grantSecret(GRANT)], {});

    const dialog = await openDelete(GRANT);
    expect(within(dialog).getByText(DELETE_SECRET_DESCRIPTION)).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: DELETE_SECRET_CONFIRM })).toBeTruthy();
  });

  it("does not read an inherited key as a connection", async () => {
    // `connections.constructor` is Object's own constructor: a plain index
    // would call this secret a live connection.
    renderList([grantSecret("constructor")], { [GRANT]: CONNECTION });

    const dialog = await openDelete("constructor");
    expect(within(dialog).getByText(DELETE_SECRET_DESCRIPTION)).toBeTruthy();
  });
});

  it("keeps all workspace secrets visible without making extra requests", () => {
    renderList(twoSecrets());
    expect(screen.getByRole("button", {name: "Manage openai"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Manage anthropic"})).toBeTruthy();
    expect(refreshMock).not.toHaveBeenCalled();
    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });

  it("shows Sends to, Legacy (no host), and every stored kind label", () => {
    renderList([
      { kind: SECRET_KIND.custom_secret, name: "grafana", host: "randy.grafana.net", shape: "token", created_at: CREATED_AT },
      { kind: SECRET_KIND.custom_secret, name: "legacy-key", shape: "token", created_at: CREATED_AT },
      { kind: SECRET_KIND.platform_key, name: "mail-smtp", created_at: CREATED_AT },
      { kind: SECRET_KIND.webhook_secret, name: "hook", created_at: CREATED_AT },
      { kind: SECRET_KIND.connection, name: "github", created_at: CREATED_AT },
      { kind: SECRET_KIND.encryption_key, name: "encryption-checkpoint", created_at: CREATED_AT },
      { kind: SECRET_KIND.unplaceable, name: "mystery", created_at: CREATED_AT },
    ]);
    expect(screen.getByText("Sends to")).toBeTruthy();
    expect(within(screen.getByText("grafana").closest("tr") as HTMLElement).getByText("randy.grafana.net")).toBeTruthy();
    const legacyRow = within(screen.getByText("legacy-key").closest("tr") as HTMLElement);
    expect(legacyRow.getByText("Legacy (no host)")).toBeTruthy();
    expect(legacyRow.getByText("Needs destination host")).toBeTruthy();
    expect(screen.getByText("Sends to randy.grafana.net")).toBeTruthy();
    expect(legacyRow.getByText("Legacy (no host) — replace or delete")).toBeTruthy();
    expect(legacyRow.queryByText("Access details unavailable")).toBeNull();
    expect(screen.getByText("Platform key")).toBeTruthy();
    expect(screen.getByText("Webhook secret")).toBeTruthy();
    expect(screen.getByText("Connected app")).toBeTruthy();
    expect(screen.getByText("Encryption key")).toBeTruthy();
    expect(screen.getByText("Unknown")).toBeTruthy();
  });

describe("SecretsList — management dialogs and protection guards", () => {
  const customSecrets = (): Secret[] => [
    { kind: SECRET_KIND.custom_secret, name: "fly", created_at: CREATED_AT },
    { kind: SECRET_KIND.custom_secret, name: "slack", created_at: CREATED_AT },
  ];

  it("reads the full restriction list for the selected dialog only and restores focus on Escape", async () => {
    const user = userEvent.setup();
    const restrictions = vi.fn(() => Array.from({length: 100}, (_, id) => ({id: String(id), name: `Fleet ${id}`})));
    const secret: Secret = {kind: "custom_secret", host: "example.test", name: "deploy", created_at: CREATED_AT,
      get restricted_fleets() {return restrictions();}};
    render(<SecretActions secret={secret} pending={false} protectedFromDelete={false} onEdit={vi.fn()} onDelete={vi.fn()} />);
    const manage = screen.getByRole("button", {name: "Manage deploy"});
    expect(restrictions).not.toHaveBeenCalled();
    expect(manage.getAttribute("aria-haspopup")).toBe("dialog");
    manage.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog").textContent).toContain("Fleet 98, Fleet 99. Available to all other fleets.");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(manage));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("test_secret_write_only_masked: stored secret is masked, Replace present, never re-revealed", async () => {
    const user = userEvent.setup();
    renderList([{ kind: SECRET_KIND.custom_secret, name: "openai-key", created_at: CREATED_AT }]);
    expect(screen.getByText("openai-key")).toBeTruthy();
    expect(screen.queryByText("Encrypted and hidden.")).toBeNull();
    expect(document.body.textContent).not.toMatch(/sk-[a-z0-9]/i);

    await user.click(screen.getByRole("button", { name: "Manage openai-key" }));
    await user.click(screen.getByRole("button", { name: "Replace value" }));
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Replace secret" })).toBeTruthy());
    expect(screen.getByText("“openai-key”")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^replace value$/i })).toBeTruthy();
    expect(screen.getByText(/re-enter every field you want to keep/i)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /reveal|show secret/i })).toBeNull();
  });

  it("disables delete for the secret used by model setup", async () => {
    const user = userEvent.setup();
    renderList(customSecrets(), undefined, "fly");

    await user.click(screen.getByRole("button", { name: "Manage fly" }));
    const protectedDelete = screen.getByRole("button", { name: "Delete secret" });
    expect((protectedDelete as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Choose another model before deleting it/)).toBeTruthy();
    await user.click(protectedDelete);

    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });

  it("does not confirm delete when the secret becomes protected while the dialog is open", async () => {
    const user = userEvent.setup();
    const secrets = customSecrets();
    const rendered = renderList(secrets);

    await user.click(screen.getByRole("button", { name: "Manage fly" }));
    await user.click(screen.getByRole("button", { name: "Delete secret" }));
    await waitFor(() => expect(screen.getByRole("alertdialog")).toBeTruthy());
    rendered.rerender(
      React.createElement(SecretsList, {
        workspaceId: "ws_1",
        secrets,
        protectedSecretName: "fly",
      }),
    );
    await user.click(screen.getByRole("button", { name: /^delete$/i }));

    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });

  it("cancels a dialog handoff when its secret row is removed", async () => {
    vi.useFakeTimers();
    try {
      const onEdit = vi.fn();
      const onDelete = vi.fn();
      const rendered = render(
        React.createElement(SecretActions, {
          secret: { kind: SECRET_KIND.custom_secret, name: "fly", created_at: CREATED_AT },
          pending: false,
          protectedFromDelete: false,
          onEdit,
          onDelete,
        }),
      );
      fireEvent.click(screen.getByRole("button", { name: "Manage fly" }));
      fireEvent.click(screen.getByRole("button", { name: "Replace value" }));
      rendered.unmount();
      await act(async () => {
        await vi.runAllTimersAsync();
      });
      expect(onEdit).not.toHaveBeenCalled();
      expect(onDelete).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(["Replace value", "Delete secret"] as const)(
    "returns keyboard focus to Manage after cancelling %s with Escape",
    async (action) => {
      renderList(customSecrets());
      const user = userEvent.setup();
      const manage = screen.getByRole("button", { name: "Manage fly" });
      await user.click(manage);
      await user.click(screen.getByRole("button", { name: action }));
      const role = action === "Replace value" ? "dialog" : "alertdialog";
      await screen.findByRole(role);
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole(role)).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(manage));
      expect(deleteSecretActionMock).not.toHaveBeenCalled();
    },
  );

  it("closes secret management via Done without replacing or deleting", async () => {
    renderList(customSecrets());
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Manage fly" }));
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });

  it("confirm on an empty-named secret is a no-op", async () => {
    const user = userEvent.setup();
    renderList([{ kind: SECRET_KIND.custom_secret, name: "", created_at: CREATED_AT }]);
    await user.click(screen.getByRole("button", { name: "Manage" }));
    await user.click(screen.getByRole("button", { name: "Delete secret" }));
    await waitFor(() => expect(screen.getByRole("alertdialog")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /^delete$/i }));
    await waitFor(() => expect(screen.getByRole("button", { name: /^delete$/i })).toBeTruthy());
    expect(deleteSecretActionMock).not.toHaveBeenCalled();
  });

  it("cancel clears target without invoking delete, and prior errors clear when reopening another secret", async () => {
    deleteSecretActionMock.mockResolvedValueOnce({ ok: false, error: "boom" });
    const user = userEvent.setup();
    renderList(customSecrets());

    await user.click(screen.getByRole("button", { name: "Manage fly" }));
    await user.click(screen.getByRole("button", { name: "Delete secret" }));
    await user.click(screen.getByRole("button", { name: /^delete$/i }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toMatch(/boom/));

    await user.click(screen.getByRole("button", { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());

    await user.click(screen.getByRole("button", { name: "Manage slack" }));
    await user.click(screen.getByRole("button", { name: "Delete secret" }));
    await waitFor(() => expect(screen.getByRole("alertdialog")).toBeTruthy());
    expect(screen.queryByRole("alert")).toBeNull();
    await user.click(screen.getByRole("button", { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(deleteSecretActionMock).toHaveBeenCalledTimes(1);
  });
});

it("keeps an accessible table and edit controls when the provider is new", () => {
  renderList([{kind: SECRET_KIND.provider_key, name: "atlas", created_at: CREATED_AT, provider: "atlas-cloud"}]);
  const table = screen.getByRole("table", {name: "Stored secrets"});
  expect(table.getAttribute("aria-busy")).toBe("false");
  expect(within(table).getAllByRole("columnheader").map(header => header.textContent))
    .toEqual(["Name", "Type", "Sends to", "Value", "Available to", "Actions"]);
  expect(within(table).getByText("Atlas Cloud key")).toBeTruthy();
  expect(within(table).getByText("Hidden")).toBeTruthy();
});

it("uses the empty state when there are no stored secrets", () => {
  renderList([]);
  expect(screen.queryByRole("table")).toBeNull();
  expect(screen.getByText("Nothing to show yet")).toBeTruthy();
});
