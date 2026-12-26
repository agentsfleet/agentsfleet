import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  resetCommonMocks,
  routerPush,
  routerRefresh,
  usePathname,
} from "./helpers/dashboard-mocks";

const createWorkspaceActionMock = vi.hoisted(() => vi.fn());

vi.mock("next/navigation", async () =>
  (await import("./helpers/dashboard-mocks")).nextNavigationMock(),
);
vi.mock("@/app/(dashboard)/actions", () => ({
  createWorkspaceAction: createWorkspaceActionMock,
}));

// The zero-workspace empty state opens the create dialog through a dynamic
// island; stub it to a marker that renders only when `open`, so the click →
// open wiring is observable without pulling next/dynamic into the test.
vi.mock(
  "@/components/domain/shared/dialogs/CreateWorkspaceDialogDynamic",
  () => ({
    default: ({
      open,
      onOpenChange,
      onSubmit,
      restoreFocus,
    }: {
      open: boolean;
      onOpenChange: (open: boolean) => void;
      onSubmit: (name: string) => void | Promise<void>;
      restoreFocus: () => void;
    }) =>
      open
        ? React.createElement(
            "div",
            { "data-testid": "create-dialog-open" },
            React.createElement(
              "button",
              {
                type: "button",
                onClick: () => onSubmit("first"),
                "data-testid": "first-submit",
              },
              "Submit",
            ),
            React.createElement(
              "button",
              {
                type: "button",
                onClick: () => {
                  onOpenChange(false);
                  restoreFocus();
                },
                "data-testid": "first-hide",
              },
              "Hide",
            ),
          )
        : null,
  }),
);

import { useWorkspaceCreationController } from "../components/layout/useWorkspaceCreation";
import {
  useWorkspaceCreation,
  WorkspaceCreationProvider,
} from "../components/layout/WorkspaceCreationProvider";
import NoWorkspaceEmptyState from "../components/layout/NoWorkspaceEmptyState";

function deferCreate() {
  let resolve: (value: unknown) => void = () => {};
  let reject: (reason?: unknown) => void = () => {};
  createWorkspaceActionMock.mockImplementationOnce(
    () =>
      new Promise((res, rej) => {
        resolve = res;
        reject = rej;
      }),
  );
  return {
    resolve: (value: unknown) => act(async () => resolve(value)),
    reject: (reason?: unknown) => act(async () => reject(reason)),
  };
}

function renderCreationHook(onSuccess = vi.fn()) {
  return renderHook(() => useWorkspaceCreation({ onSuccess }), {
    wrapper: WorkspaceCreationProvider,
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  window.sessionStorage.clear();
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

describe("useWorkspaceCreation", () => {
  it("does not start a second controller attempt while one is pending", async () => {
    const deferred = deferCreate();
    const hook = renderHook(() =>
      useWorkspaceCreationController({
        onSuccess: vi.fn(),
        onFailure: vi.fn(),
        onDetachedFailure: vi.fn(),
      }),
    );
    const owner = Symbol("pending-create");
    const callbacks = { onSuccess: vi.fn() };

    act(() => {
      void hook.result.current.create("first", owner, callbacks);
      void hook.result.current.create("second", owner, callbacks);
    });
    await waitFor(() => expect(hook.result.current.pending).toBe(true));
    expect(createWorkspaceActionMock).toHaveBeenCalledOnce();

    await deferred.resolve({
      ok: true,
      data: { workspace_id: "ws_first", name: "first" },
    });
  });

  it("requires the shared provider", () => {
    expect(() =>
      renderHook(() =>
        useWorkspaceCreation({
          onSuccess: vi.fn(),
        }),
      ),
    ).toThrow("useWorkspaceCreation requires WorkspaceCreationProvider");
  });

  it("ignores a rejected action after the provider unmounts", async () => {
    const deferred = deferCreate();
    const onSuccess = vi.fn();
    const hook = renderCreationHook(onSuccess);
    act(() => {
      void hook.result.current.create("unmounted");
    });
    await waitFor(() => expect(hook.result.current.pending).toBe(true));
    hook.unmount();
    await deferred.reject(new Error("network unavailable"));
    expect(onSuccess).not.toHaveBeenCalled();
  });

  it("refreshes once after an uncertain failure without replaying the create", async () => {
    createWorkspaceActionMock.mockRejectedValueOnce(new Error("request timed out"));
    const hook = renderCreationHook();

    await act(async () => hook.result.current.create("recover-me"));

    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
    expect(createWorkspaceActionMock).toHaveBeenCalledWith({ name: "recover-me" });
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    expect(hook.result.current.error).toMatch(
      /refreshing the workspace list.*before retrying/i,
    );
  });

  it("keeps creation locked until uncertain-response reconciliation settles", async () => {
    const settledName = "after-refresh";
    let settleRefresh: () => void = () => {};
    routerRefresh.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          settleRefresh = resolve;
        }),
    );
    createWorkspaceActionMock
      .mockRejectedValueOnce(new Error("response lost"))
      .mockResolvedValueOnce({
        ok: true,
        data: { workspace_id: "ws_after_refresh", name: settledName },
      });
    const hook = renderCreationHook();

    act(() => {
      void hook.result.current.create("possibly-committed");
    });
    await waitFor(() => expect(hook.result.current.pending).toBe(true));
    expect(hook.result.current.locked).toBe(true);

    await act(async () => hook.result.current.create("must-not-run-yet"));
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);

    await act(async () => settleRefresh());
    await waitFor(() => expect(hook.result.current.pending).toBe(false));

    await act(async () => hook.result.current.create(settledName));
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(2);
  });

  it("handles completion after the Strict Mode effect replay", async () => {
    const deferred = deferCreate();
    const onSuccess = vi.fn();
    const hook = renderHook(() => useWorkspaceCreation({ onSuccess }), {
      wrapper: ({ children }) =>
        React.createElement(
          React.StrictMode,
          null,
          React.createElement(WorkspaceCreationProvider, null, children),
        ),
    });

    act(() => {
      void hook.result.current.create("strict");
    });
    await deferred.resolve({
      ok: true,
      data: { workspace_id: "ws_strict", name: "strict" },
    });

    expect(onSuccess).toHaveBeenCalledWith({
      workspace_id: "ws_strict",
      name: "strict",
    });
  });

  it("upserts a repeated workspace id in the optimistic list", async () => {
    createWorkspaceActionMock
      .mockResolvedValueOnce({
        ok: true,
        data: { workspace_id: "ws_same", name: "first" },
      })
      .mockResolvedValueOnce({
        ok: true,
        data: { workspace_id: "ws_other", name: "other" },
      })
      .mockResolvedValueOnce({
        ok: true,
        data: { workspace_id: "ws_same", name: "renamed" },
      });
    const hook = renderCreationHook();

    await act(async () => hook.result.current.create("first"));
    expect(hook.result.current.createdWorkspaces).toEqual([
      { id: "ws_same", name: "first" },
    ]);
    await act(async () => hook.result.current.create("other"));
    await act(async () => hook.result.current.create("renamed"));
    expect(hook.result.current.createdWorkspaces).toEqual([
      { id: "ws_same", name: "renamed" },
      { id: "ws_other", name: "other" },
    ]);
  });

  it("releases route settlement when the created workspace is in the pathname", async () => {
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: true,
      data: { workspace_id: "ws_new", name: "new" },
    });
    const hook = renderCreationHook();
    await act(async () => hook.result.current.create("new"));
    expect(hook.result.current.locked).toBe(true);
    usePathname.mockReturnValue("/w/ws_new/fleets");
    hook.rerender();
    await waitFor(() => expect(hook.result.current.locked).toBe(false));
  });

  it("keeps late creation settlement locked across an unrelated route change", async () => {
    const deferred = deferCreate();
    usePathname.mockReturnValue("/settings/billing");
    const firstSuccess = vi.fn();
    const currentSuccess = vi.fn();
    const hook = renderHook(
      ({ onSuccess }) => useWorkspaceCreation({ onSuccess }),
      {
        initialProps: { onSuccess: firstSuccess },
        wrapper: WorkspaceCreationProvider,
      },
    );

    act(() => {
      void hook.result.current.create("late");
    });
    await waitFor(() => expect(hook.result.current.pending).toBe(true));
    usePathname.mockReturnValue("/settings/models");
    hook.rerender({ onSuccess: currentSuccess });
    await deferred.resolve({
      ok: true,
      data: { workspace_id: "ws_late", name: "late" },
    });

    expect(firstSuccess).not.toHaveBeenCalled();
    expect(currentSuccess).toHaveBeenCalledOnce();
    expect(hook.result.current.locked).toBe(true);
    usePathname.mockReturnValue("/w/ws_late/fleets");
    hook.rerender({ onSuccess: currentSuccess });
    await waitFor(() => expect(hook.result.current.locked).toBe(false));
  });

  it("releases route settlement when refreshed workspace data confirms creation", async () => {
    let knownWorkspaceIds: string[] = [];
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: true,
      data: { workspace_id: "ws_confirmed", name: "confirmed" },
    });
    const hook = renderHook(
      () => useWorkspaceCreation({ onSuccess: vi.fn() }),
      {
        wrapper: ({ children }) => (
          <WorkspaceCreationProvider knownWorkspaceIds={knownWorkspaceIds}>
            {children}
          </WorkspaceCreationProvider>
        ),
      },
    );
    await act(async () => hook.result.current.create("confirmed"));
    expect(hook.result.current.locked).toBe(true);

    knownWorkspaceIds = ["ws_confirmed"];
    hook.rerender();
    await waitFor(() => expect(hook.result.current.locked).toBe(false));
  });
});

describe("NoWorkspaceEmptyState", () => {
  function renderEmptyState() {
    usePathname.mockReturnValue("/");
    return render(
      React.createElement(
        WorkspaceCreationProvider,
        null,
        React.createElement(NoWorkspaceEmptyState),
      ),
    );
  }

  it("renders the create-first surface and opens the dialog on click", async () => {
    renderEmptyState();

    expect(screen.getByText(/no workspace yet/i)).toBeTruthy();
    // Closed by default.
    expect(screen.queryByTestId("create-dialog-open")).toBeNull();

    await userEvent.click(screen.getByTestId("create-first-workspace"));
    expect(screen.getByTestId("create-dialog-open")).toBeTruthy();
    await userEvent.click(screen.getByTestId("first-hide"));
    expect(screen.queryByTestId("create-dialog-open")).toBeNull();
  });

  it("navigates on first-workspace creation and offers navigation recovery without a second create", async () => {
    createWorkspaceActionMock.mockResolvedValueOnce({
      ok: true,
      data: { workspace_id: "ws_first", name: "first" },
    });
    renderEmptyState();
    await userEvent.click(screen.getByTestId("create-first-workspace"));
    await userEvent.click(screen.getByTestId("first-submit"));
    await waitFor(() =>
      expect(routerPush).toHaveBeenCalledWith("/w/ws_first/fleets/new"),
    );
    const recovery = screen.getByTestId("create-first-workspace");
    expect(recovery.textContent).toBe("New fleet");
    fireEvent.click(recovery);
    expect(routerPush).toHaveBeenLastCalledWith("/w/ws_first/fleets/new");
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
  });

  it("stays on the empty root when first-workspace creation finishes after Hide", async () => {
    const deferred = deferCreate();
    renderEmptyState();
    await userEvent.click(screen.getByTestId("create-first-workspace"));
    await userEvent.click(screen.getByTestId("first-submit"));
    await waitFor(() =>
      expect(
        screen
          .getByTestId("create-first-workspace")
          .getAttribute("aria-disabled"),
      ).toBe("true"),
    );
    await userEvent.click(screen.getByTestId("first-hide"));
    expect(document.activeElement).toBe(
      screen.getByTestId("create-first-workspace"),
    );
    expect(
      screen
        .getByTestId("create-first-workspace")
        .getAttribute("aria-disabled"),
    ).toBe("true");
    await userEvent.click(screen.getByTestId("create-first-workspace"));
    expect(screen.queryByTestId("create-dialog-open")).toBeNull();
    await deferred.resolve({
      ok: true,
      data: { workspace_id: "ws_first", name: "first" },
    });
    expect(routerRefresh).not.toHaveBeenCalled();
    expect(routerPush).not.toHaveBeenCalled();
    const recovery = screen.getByTestId("create-first-workspace");
    expect(recovery.textContent).toBe("New fleet");
    await userEvent.click(recovery);
    expect(routerPush).toHaveBeenCalledWith("/w/ws_first/fleets/new");
    expect(createWorkspaceActionMock).toHaveBeenCalledTimes(1);
  });

  it("keeps a rejected first-workspace action readable, and longer under the pointer, without navigating", async () => {
    const deferred = deferCreate();
    renderEmptyState();
    await userEvent.click(screen.getByTestId("create-first-workspace"));
    await userEvent.click(screen.getByTestId("first-submit"));
    await waitFor(() =>
      expect(
        screen
          .getByTestId("create-first-workspace")
          .getAttribute("aria-disabled"),
      ).toBe("true"),
    );
    await userEvent.click(screen.getByTestId("first-hide"));
    vi.useFakeTimers();
    await deferred.reject(new Error("network unavailable"));
    expect(screen.getByTestId("workspace-toast").textContent).toContain(
      "Couldn't create workspace",
    );
    expect(routerPush).not.toHaveBeenCalled();
    const toast = screen.getByTestId("workspace-toast");
    await act(async () => vi.advanceTimersByTimeAsync(7_000));
    fireEvent.mouseEnter(toast);
    await act(async () => vi.advanceTimersByTimeAsync(60_000));
    expect(toast.getAttribute("aria-hidden")).toBe("false");
    fireEvent.mouseLeave(toast);
    await act(async () => vi.advanceTimersByTimeAsync(999));
    expect(toast.getAttribute("aria-hidden")).toBe("false");
    await act(async () => vi.advanceTimersByTimeAsync(1));
    expect(toast.textContent).toContain("Couldn't create workspace");
    expect(toast.getAttribute("aria-hidden")).toBe("true");
    await act(async () => vi.advanceTimersByTimeAsync(250));
    expect(screen.getByTestId("workspace-toast").textContent).toBe("");
  });
});
