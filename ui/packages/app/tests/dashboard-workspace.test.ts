import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  resetCommonMocks,
  routerPush,
  routerRefresh,
  usePathname,
} from "./helpers/dashboard-mocks";
import { EVENTS } from "@/lib/analytics/events";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";

const { captureProductEventMock, createWorkspaceActionMock } = vi.hoisted(() => ({
  captureProductEventMock: vi.fn(),
  createWorkspaceActionMock: vi.fn(),
}));

vi.mock("@/lib/analytics/posthog", async (orig) => {
  const actual = await orig<typeof import("@/lib/analytics/posthog")>();
  return { ...actual, captureProductEvent: captureProductEventMock };
});
vi.mock("@/app/(dashboard)/actions", () => ({
  createWorkspaceAction: createWorkspaceActionMock,
}));

vi.mock("next/navigation", async () =>
  (await import("./helpers/dashboard-mocks")).nextNavigationMock(),
);
vi.mock("next/link", async () =>
  (await import("./helpers/dashboard-mocks")).nextLinkMock(),
);
vi.mock("@clerk/nextjs", async () =>
  (await import("./helpers/dashboard-mocks")).clerkMock(),
);
vi.mock("@clerk/nextjs/server", async () =>
  (await import("./helpers/dashboard-mocks")).clerkServerMock(),
);
vi.mock("@/lib/workspace", async () =>
  (await import("./helpers/dashboard-mocks")).workspaceMock(),
);
vi.mock("@phosphor-icons/react/ssr", async () =>
  (await import("./helpers/dashboard-mocks")).phosphorMock(),
);
vi.mock("@agentsfleet/design-system", async (orig) => {
  const h = await import("./helpers/dashboard-mocks");
  return {
    ...h.designSystemCore(await orig<Record<string, unknown>>()),
    ...h.designSystemDropdown(),
  };
});

import WorkspaceSwitcher from "../components/layout/WorkspaceSwitcher";
import NoWorkspaceEmptyState from "../components/layout/NoWorkspaceEmptyState";
import { WorkspaceCreationProvider } from "../components/layout/WorkspaceCreationProvider";

beforeEach(() => {
  vi.clearAllMocks();
  resetCommonMocks({ pathname: "/w/ws_1" });
  createWorkspaceActionMock.mockResolvedValue({
    ok: true,
    data: { workspace_id: "ws_new", name: "fresh-name" },
  });
});
afterEach(() => {
  vi.useRealTimers();
  cleanup();
});

const DEFAULT_WORKSPACES = [
  { id: "ws_1", name: "Alpha", ...OWN_ACCOUNT },
  { id: "ws_2", name: "Beta", ...OWN_ACCOUNT },
];

describe("WorkspaceSwitcher component", () => {
  async function activateWorkspaceMenu() {
    await act(async () => {
      fireEvent.click(screen.getByTestId("workspace-switcher"));
      await import("../components/layout/WorkspaceSwitcherMenu");
      await Promise.resolve();
    });
    expect(screen.getByTestId("workspace-new")).toBeTruthy();
  }

  async function renderSwitcher(
    props: {
      workspaces?: Array<{ id: string; name: string | null }>;
    } = {},
  ) {
    const view = render(
      React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(WorkspaceSwitcher, {
          workspaces: props.workspaces ?? DEFAULT_WORKSPACES,
        } as never),
      ),
    );
    await activateWorkspaceMenu();
    return view;
  }

  async function renderCreationTree(extra: React.ReactNode = React.createElement(NoWorkspaceEmptyState)) {
    const view = render(
      React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(
          React.Fragment,
          null,
          React.createElement(WorkspaceSwitcher, { workspaces: [] }),
          extra,
        ),
      ),
    );
    await activateWorkspaceMenu();
    return view;
  }

  function deferWorkspaceAction() {
    let resolve: (value: unknown) => void = () => {};
    createWorkspaceActionMock.mockImplementationOnce(
      () =>
        new Promise((next) => {
          resolve = next;
        }),
    );
    return (value: unknown) => act(async () => resolve(value));
  }

  async function enterWorkspaceName(name = "test-workspace") {
    fireEvent.change(await screen.findByTestId("workspace-name-input"), {
      target: { value: name },
    });
  }

  const LONG_NAME = "A".repeat(128);

  it.each([
    {
      label: "empty workspace list shows No workspace and Create affordance",
      pathname: "/",
      workspaces: [] as Array<{ id: string; name: string | null }>,
      expectedLabel: "No workspace",
      extraCheck: () => {
        expect(screen.getByTestId("workspace-new")).toBeTruthy();
        expect(screen.queryByTestId("workspace-manage")).toBeNull();
      },
    },
    {
      label: "renders active routed workspace label with no Manage item",
      pathname: "/w/ws_1",
      workspaces: DEFAULT_WORKSPACES,
      expectedLabel: "Alpha",
      extraCheck: () => {
        expect(screen.queryByTestId("workspace-manage")).toBeNull();
      },
    },
    {
      label: "uses oldest visible workspace when no route is active",
      pathname: "/",
      workspaces: DEFAULT_WORKSPACES,
      expectedLabel: "Alpha",
      extraCheck: () => {},
    },
    {
      label: "uses calm label when workspace name is absent",
      pathname: "/",
      workspaces: [{ id: "ws_only", name: null, ...OWN_ACCOUNT }],
      expectedLabel: "Unnamed workspace",
      extraCheck: () => {},
    },
    {
      label: "shows safe routed label when bounded list omits active workspace",
      pathname: "/w/ws_unknown/fleets",
      workspaces: [
        { id: "ws_a", name: "Alpha", ...OWN_ACCOUNT },
        { id: "ws_b", name: "Beta", ...OWN_ACCOUNT },
      ],
      expectedLabel: "Current workspace",
      extraCheck: () => {
        expect(screen.queryByText("ws_unknown")).toBeNull();
        expect(screen.getByRole("menuitem", { name: "Current workspace" })).toBeTruthy();
      },
    },
    {
      label: "keeps a long workspace name whole in its title",
      pathname: "/w/ws_long",
      workspaces: [{ id: "ws_long", name: LONG_NAME, ...OWN_ACCOUNT }],
      expectedLabel: LONG_NAME,
      extraCheck: () => {
        expect(
          within(screen.getByTestId("workspace-switcher")).getByTitle(LONG_NAME).textContent,
        ).toContain(LONG_NAME);
      },
    },
  ])("trigger label: $label", async ({ pathname, workspaces, expectedLabel, extraCheck }) => {
    usePathname.mockReturnValue(pathname);
    await renderSwitcher({ workspaces });
    expect(screen.getByRole("button", { name: /workspace and account menu/i }).textContent).toContain(
      expectedLabel,
    );
    extraCheck();
  });

  it.each([
    {
      label: "navigates to same section sub-path, tracks analytics, and shows toast",
      pathname: "/w/ws_1/fleets",
      workspaces: DEFAULT_WORKSPACES,
      pickIndex: 1,
      expectedPush: "/w/ws_2/fleets",
      expectedEventId: "ws_2",
      expectedToast: "Workspace changed to Beta.",
    },
    {
      label: "collapses resource-detail path to its section on switch",
      pathname: "/w/ws_1/fleets/fleet_abc",
      workspaces: DEFAULT_WORKSPACES,
      pickIndex: 1,
      expectedPush: "/w/ws_2/fleets",
      expectedEventId: "ws_2",
      expectedToast: null,
    },
    {
      label: "navigates into displayed fallback workspace from a tenant page",
      pathname: "/settings/billing",
      workspaces: DEFAULT_WORKSPACES,
      pickIndex: 0,
      expectedPush: "/w/ws_1/fleets/new",
      expectedEventId: "ws_1",
      expectedToast: null,
    },
    {
      label: "uses calm fallback in switch toast when workspace has no name",
      pathname: "/w/ws_1",
      workspaces: [
        { id: "ws_1", name: "Alpha", ...OWN_ACCOUNT },
        { id: "ws_no_name", name: null, ...OWN_ACCOUNT },
      ],
      pickIndex: 1,
      expectedPush: "/w/ws_no_name/fleets/new",
      expectedEventId: "ws_no_name",
      expectedToast: "Workspace changed to Unnamed workspace.",
    },
    {
      label: "picking the active workspace is a no-op",
      pathname: "/w/ws_1",
      workspaces: DEFAULT_WORKSPACES,
      pickIndex: 0,
      expectedPush: null,
      expectedEventId: null,
      expectedToast: null,
    },
  ])(
    "switch routing: $label",
    async ({ pathname, workspaces, pickIndex, expectedPush, expectedEventId, expectedToast }) => {
      const user = userEvent.setup({ delay: null });
      usePathname.mockReturnValue(pathname);
      await renderSwitcher({ workspaces });
      const items = within(screen.getByTestId("workspace-list-scroll")).getAllByRole("menuitem");
      await user.click(items[pickIndex]!);
      if (expectedPush) {
        await waitFor(() => expect(routerPush).toHaveBeenCalledWith(expectedPush));
        expect(captureProductEventMock).toHaveBeenCalledWith(EVENTS.workspace_switched, {
          workspace_id: expectedEventId,
        });
        if (expectedToast) {
          await waitFor(() => expect(screen.getByText(expectedToast)).toBeTruthy());
        }
      } else {
        await new Promise((r) => setTimeout(r, 10));
        expect(routerPush).not.toHaveBeenCalled();
        expect(captureProductEventMock).not.toHaveBeenCalled();
      }
    },
  );

  it("opens Orbit in a separate tab only from the account menu", async () => {
    await renderSwitcher();
    const game = screen.getByRole("link", { name: /Play Orbit/ });
    expect(game.getAttribute("href")).toBe("/orbit.html#account-menu");
    expect(game.getAttribute("target")).toBe("_blank");
    expect(game.getAttribute("rel")).toContain("noopener");
  });

  it("opens the create dialog from the Create workspace item", async () => {
    const user = userEvent.setup({ delay: null });
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await waitFor(() =>
      expect(screen.getByTestId("workspace-name-input")).toBeTruthy(),
    );
  });

  it("keeps the create action outside the scrolling workspace list", async () => {
    const manyWorkspaces = Array.from({ length: 32 }, (_, index) => ({
      id: `ws_${index}`,
      name: `Workspace ${index}`,
      ...OWN_ACCOUNT,
    }));
    await renderSwitcher({ workspaces: manyWorkspaces });
    const list = screen.getByTestId("workspace-list-scroll");
    expect(list.contains(screen.getByTestId("workspace-new"))).toBe(false);
  });

  it("clears the workspace switch toast after the notice timeout", async () => {
    vi.useFakeTimers();
    await renderSwitcher();
    const items = within(screen.getByTestId("workspace-list-scroll")).getAllByRole("menuitem");
    fireEvent.click(items[1]!);
    expect(screen.getByText("Workspace changed to Beta.")).toBeTruthy();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(8_100);
    });
    expect(screen.getByText("Workspace changed to Beta.")).toBeTruthy();
    expect(
      screen.getByTestId("workspace-toast").getAttribute("aria-hidden"),
    ).toBe("true");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(250);
    });
    expect(screen.queryByText("Workspace changed to Beta.")).toBeNull();
  });

  it("creates a workspace from the dropdown item and shows the created toast", async () => {
    const user = userEvent.setup({ delay: null });
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: true,
      data: { workspace_id: "ws_inline", name: "inline-prod" },
    });
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await user.type(
      await screen.findByTestId("workspace-name-input"),
      "inline-prod",
    );
    await user.click(screen.getByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(screen.getByText("Workspace created: inline-prod.")).toBeTruthy(),
    );
    expect(screen.getByRole("menuitem", { name: "inline-prod" })).toBeTruthy();
    expect(routerPush).toHaveBeenCalledWith("/w/ws_inline/fleets/new");
    expect(
      screen.getByTestId("workspace-new").getAttribute("aria-disabled"),
    ).toBe("true");
  });

  it("shows a duplicate-name conflict and refreshes the workspace list once", async () => {
    const user = userEvent.setup({ delay: null });
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: false,
      errorCode: "UZ-WORKSPACE-001",
      error: "A workspace with this name already exists",
    });
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    const input = (await screen.findByTestId(
      "workspace-name-input",
    )) as HTMLInputElement;
    await user.type(input, "kept-name");
    await user.click(screen.getByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(screen.getByTestId("workspace-create-error").textContent).toMatch(
        /already exists.*refreshing the workspace list.*before retrying/i,
      ),
    );
    expect(input.value).toBe("kept-name");
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    expect(routerPush).not.toHaveBeenCalled();
  });

  it("test_react19_transitions_and_optimistic_rollbacks_are_stable", async () => {
    const user = userEvent.setup({ delay: null });
    createWorkspaceActionMock.mockRejectedValueOnce(
      new Error("network unavailable"),
    );
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("network-failure");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(
        screen.getByTestId("workspace-create-error").textContent,
      ).toContain("Couldn't create workspace"),
    );
    expect(routerPush).not.toHaveBeenCalled();
  });

  it("uses an attempt guard to block same-frame duplicate submissions", async () => {
    const release = deferWorkspaceAction();
    const user = userEvent.setup({ delay: null });
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("once");
    const form = await screen.findByTestId("workspace-create-form");
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
    await release({
      ok: true,
      data: { workspace_id: "ws_once", name: "once" },
    });
  });

  it("keeps creation running after Hide and does not navigate on late success", async () => {
    const release = deferWorkspaceAction();
    const user = userEvent.setup({ delay: null });
    usePathname.mockReturnValue("/w/ws_1/fleets");
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("background");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(
        (screen.getByTestId("workspace-create-submit") as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );
    await user.click(screen.getByRole("button", { name: "Hide" }));
    expect(
      screen.getByText("Workspace creation continues in the background."),
    ).toBeTruthy();
    expect(screen.queryByTestId("workspace-name-input")).toBeNull();
    expect(
      screen.getByTestId("workspace-new").getAttribute("aria-disabled"),
    ).toBe("true");

    await release({
      ok: true,
      data: { workspace_id: "ws_background", name: "background" },
    });
    await waitFor(() =>
      expect(screen.getByText("Workspace created: background.")).toBeTruthy(),
    );
    expect(screen.getByRole("menuitem", { name: "background" })).toBeTruthy();
    expect(routerPush).not.toHaveBeenCalled();
    expect(routerRefresh).toHaveBeenCalledOnce();
  });

  it("locks both creation surfaces while a hidden first-workspace request is running", async () => {
    const release = deferWorkspaceAction();
    const user = userEvent.setup({ delay: null });
    await renderCreationTree();

    await user.click(screen.getByTestId("create-first-workspace"));
    await enterWorkspaceName("shared");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(
        (screen.getByTestId("workspace-create-submit") as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );
    await user.click(screen.getByRole("button", { name: "Hide" }));
    expect(
      screen.getByTestId("workspace-new").getAttribute("aria-disabled"),
    ).toBe("true");
    await user.click(screen.getByTestId("workspace-new"));
    expect(screen.queryByTestId("workspace-name-input")).toBeNull();
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);

    await release({
      ok: true,
      data: { workspace_id: "ws_shared", name: "shared" },
    });
    await waitFor(() =>
      expect(screen.getByRole("menuitem", { name: "shared" })).toBeTruthy(),
    );
    expect(
      screen.getByTestId("workspace-new").getAttribute("aria-disabled"),
    ).toBe("true");
    expect(screen.getByTestId("create-first-workspace").textContent).toBe(
      "New fleet",
    );
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
  });

  it("locks the empty-state create path while switcher navigation settles", async () => {
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: true,
      data: { workspace_id: "ws_switcher", name: "switcher" },
    });
    const user = userEvent.setup({ delay: null });
    await renderCreationTree();

    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("switcher");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(routerPush).toHaveBeenCalledWith("/w/ws_switcher/fleets/new"),
    );
    expect(
      screen.getByTestId("workspace-new").getAttribute("aria-disabled"),
    ).toBe("true");
    expect(screen.getByTestId("create-first-workspace").textContent).toBe(
      "New fleet",
    );
    await user.click(screen.getByTestId("create-first-workspace"));
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
  });

  it("detaches an unmounted page owner before late completion can navigate", async () => {
    let resolveAction: (value: unknown) => void = () => {};
    usePathname.mockReturnValue("/");
    createWorkspaceActionMock.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveAction = resolve;
        }),
    );
    function Tree({ showEmptyState }: { showEmptyState: boolean }) {
      React.useLayoutEffect(() => {
        if (!showEmptyState) {
          resolveAction({
            ok: true,
            data: { workspace_id: "ws_after_unmount", name: "after-unmount" },
          });
        }
      }, [showEmptyState]);
      return React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(
          React.Fragment,
          null,
          React.createElement(WorkspaceSwitcher, { workspaces: [] }),
          showEmptyState ? React.createElement(NoWorkspaceEmptyState) : null,
        ),
      );
    }
    const user = userEvent.setup({ delay: null });
    const view = render(React.createElement(Tree, { showEmptyState: true }));
    await activateWorkspaceMenu();
    await user.click(screen.getByTestId("create-first-workspace"));
    await enterWorkspaceName("after-unmount");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(
        (screen.getByTestId("workspace-create-submit") as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );

    view.rerender(React.createElement(Tree, { showEmptyState: false }));
    await waitFor(() =>
      expect(
        screen.getByText("Workspace created: after-unmount."),
      ).toBeTruthy(),
    );
    expect(routerPush).not.toHaveBeenCalled();
    expect(routerRefresh).not.toHaveBeenCalled();
    expect(
      screen.getByRole("menuitem", { name: "after-unmount" }),
    ).toBeTruthy();
  });

  it("keeps a switcher attempt attached when an empty-state sibling unmounts", async () => {
    const release = deferWorkspaceAction();
    function Tree({ showEmptyState }: { showEmptyState: boolean }) {
      return React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(
          React.Fragment,
          null,
          React.createElement(WorkspaceSwitcher, { workspaces: [] }),
          showEmptyState ? React.createElement(NoWorkspaceEmptyState) : null,
        ),
      );
    }
    const user = userEvent.setup({ delay: null });
    const view = render(React.createElement(Tree, { showEmptyState: true }));
    await activateWorkspaceMenu();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("owner");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    view.rerender(React.createElement(Tree, { showEmptyState: false }));

    await release({
      ok: true,
      data: { workspace_id: "ws_owner", name: "owner" },
    });
    await waitFor(() =>
      expect(routerPush).toHaveBeenCalledWith("/w/ws_owner/fleets/new"),
    );
  });

  it("uses the route committed in the same layout before detached completion settles", async () => {
    let resolveAction: (value: unknown) => void = () => {};
    usePathname.mockReturnValue("/");
    createWorkspaceActionMock.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveAction = resolve;
        }),
    );
    function ReleaseAfterRouteCommit({ release }: { release: boolean }) {
      React.useLayoutEffect(() => {
        if (release) {
          resolveAction({
            ok: true,
            data: { workspace_id: "ws_route_commit", name: "route-commit" },
          });
        }
      }, [release]);
      return null;
    }
    function Tree({ release }: { release: boolean }) {
      return React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(
          React.Fragment,
          null,
          React.createElement(WorkspaceSwitcher, { workspaces: [] }),
          React.createElement(ReleaseAfterRouteCommit, { release }),
        ),
      );
    }
    const user = userEvent.setup({ delay: null });
    const view = render(React.createElement(Tree, { release: false }));
    await activateWorkspaceMenu();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("route-commit");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await user.click(screen.getByRole("button", { name: "Hide" }));

    usePathname.mockReturnValue("/w/ws_existing/fleets");
    view.rerender(React.createElement(Tree, { release: true }));
    await waitFor(() => expect(routerRefresh).toHaveBeenCalledTimes(1));
    expect(routerPush).not.toHaveBeenCalled();
  });

  it("keeps a late detached failure out of the next dialog session", async () => {
    const release = deferWorkspaceAction();
    const user = userEvent.setup({ delay: null });
    await renderSwitcher();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("late-failure");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    await waitFor(() =>
      expect(
        (screen.getByTestId("workspace-create-submit") as HTMLButtonElement)
          .disabled,
      ).toBe(true),
    );
    await user.click(screen.getByRole("button", { name: "Hide" }));
    await user.click(screen.getByTestId("workspace-new"));
    expect(screen.queryByTestId("workspace-name-input")).toBeNull();

    await release({
      ok: false,
      errorCode: "UZ-AUTH-401",
      error: "Missing tenant context on session",
    });
    await waitFor(() =>
      expect(screen.getByTestId("workspace-toast").textContent).toContain(
        "Your session expired",
      ),
    );
    expect(screen.getByTestId("workspace-toast").textContent).toMatch(
      /refreshing the workspace list.*before retrying/i,
    );
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    await user.click(screen.getByTestId("workspace-new"));
    expect(await screen.findByTestId("workspace-name-input")).toBeTruthy();
    expect(screen.queryByTestId("workspace-create-error")).toBeNull();
  });

  it("restores focus to the workspace switcher after Cancel", async () => {
    const user = userEvent.setup({ delay: null });
    await renderSwitcher();
    const trigger = screen.getByTestId("workspace-switcher");
    await user.click(screen.getByTestId("workspace-new"));
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("invalidates completion as the provider layout unmounts", async () => {
    let resolveAction: (value: unknown) => void = () => {};
    createWorkspaceActionMock.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveAction = resolve;
        }),
    );
    function ReleaseOnLayoutCleanup() {
      React.useLayoutEffect(
        () => () => {
          resolveAction({
            ok: true,
            data: { workspace_id: "ws_late", name: "late" },
          });
        },
        [],
      );
      return React.createElement(WorkspaceSwitcher, { workspaces: [] } as never);
    }
    const user = userEvent.setup({ delay: null });
    const view = render(
      React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(ReleaseOnLayoutCleanup),
      ),
    );
    await activateWorkspaceMenu();
    await user.click(screen.getByTestId("workspace-new"));
    await enterWorkspaceName("layout-unmount");
    await user.click(await screen.findByTestId("workspace-create-submit"));
    // Exclude the initial stale-shell recovery; late completion must cause no refresh.
    routerRefresh.mockClear();
    view.unmount();
    await act(async () => {});
    expect(routerPush).not.toHaveBeenCalled();
    expect(routerRefresh).not.toHaveBeenCalled();
  });
});
