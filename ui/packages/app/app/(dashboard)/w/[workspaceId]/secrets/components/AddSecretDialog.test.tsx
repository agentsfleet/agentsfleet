import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

const { createSecretActionMock, refreshMock, analyticsMock } = vi.hoisted(() => ({
  createSecretActionMock: vi.fn(),
  refreshMock: vi.fn(),
  analyticsMock: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: refreshMock, push: vi.fn() }),
}));
vi.mock("../actions", () => ({
  createSecretAction: createSecretActionMock,
  replaceSecretAction: vi.fn(),
}));
vi.mock("@/lib/analytics/posthog", () => ({
  captureProductEvent: analyticsMock,
}));

// Dialog tests own dialog/form wiring; island-dynamic.test covers next/dynamic,
// so this suite renders the real form without the framework loader race.
vi.mock("@/components/domain/shared/dialogs/AddSecretFormDynamic", async () => {
  const ReactModule = await import("react");
  const { default: AddSecretForm } = await import("./AddSecretForm");
  type AddSecretFormProps = Parameters<typeof AddSecretForm>[0];
  const AddSecretFormDynamicMock = (props: AddSecretFormProps) =>
    ReactModule.createElement(AddSecretForm, props);
  return { default: AddSecretFormDynamicMock };
});

import AddSecretDialog from "./AddSecretDialog";

describe("AddSecretDialog", () => {
  beforeEach(() => vi.resetAllMocks());
  afterEach(cleanup);

  it("mounts dialog content on trigger click and shows one-time storage notice once", async () => {
    const user = userEvent.setup();
    render(<AddSecretDialog workspaceId="ws_1" />);
    expect(screen.getByRole("button", { name: "Add secret" })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Add secret" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("heading", { name: "Add secret" })).toBeTruthy();
    expect(await screen.findByLabelText("Token")).toHaveProperty("type", "password");
    expect(
      await screen.findAllByText("Secret values are hidden after saving. You can replace them later."),
    ).toHaveLength(1);
  });

  it("blocks dismissal while saving, then closes onDone and refreshes", async () => {
    const save = Promise.withResolvers<{ ok: true; data: { name: string } }>();
    createSecretActionMock.mockReturnValue(save.promise);
    const user = userEvent.setup();
    render(<AddSecretDialog workspaceId="ws_1" />);

    await user.click(screen.getByRole("button", { name: "Add secret" }));
    await user.type(await screen.findByLabelText(/^name$/i), "stripe");
    await user.type(screen.getByLabelText("Sends to"), "api.stripe.com");
    await user.type(screen.getByLabelText("Token"), "sk-test");
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Add secret" }));

    expect(screen.getByRole("button", { name: "Close" })).toHaveProperty("disabled", true);
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog")).toBeTruthy();

    await act(async () => {
      save.resolve({ ok: true, data: { name: "stripe" } });
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(refreshMock).toHaveBeenCalledTimes(1);
  });

  it.each(["Close", "Cancel"] as const)("dismisses via %s without calling createSecretAction", async (buttonName) => {
    const user = userEvent.setup();
    render(<AddSecretDialog workspaceId="ws_1" />);
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: buttonName }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(createSecretActionMock).not.toHaveBeenCalled();
  });
});
