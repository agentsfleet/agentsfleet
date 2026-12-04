import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
vi.mock("@/lib/auth/client", () => ({ useCurrentUser: () => ({ userId: "reader" }), AuthSignOutButton: ({ children }: { children: React.ReactNode }) => children }));

const { pathname } = vi.hoisted(() => ({ pathname: vi.fn() }));
vi.mock("next/navigation", () => ({
  usePathname: pathname,
  useRouter: () => ({ push: vi.fn() }),
}));
vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: vi.fn() }));
vi.mock("@/components/domain/shared/dialogs/CreateWorkspaceDialogDynamic", () => ({ default: () => null }));
vi.mock("@/components/layout/WorkspaceCreationProvider", () => ({
  useWorkspaceCreation: () => ({
    createdWorkspaces: [], locked: false, pending: false, error: null,
    reset: vi.fn(), dismiss: vi.fn(), create: vi.fn(), showNotice: vi.fn(),
  }),
}));

import WorkspaceSwitcherMenu from "@/components/layout/WorkspaceSwitcherMenu";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";

// Every listed workspace names its account and the caller's role in it; these
// are all the caller's own, the shape a solo account's list has.
beforeEach(() => { pathname.mockReturnValue("/w/ws_0/fleets"); });
afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe("lazy workspace menu entry focus", () => {
  it("focuses the identity header and keeps submenu arrow navigation working", async () => {
    const workspaces = Array.from({ length: 32 }, (_, index) => ({
      id: `ws_${index}`, name: `Workspace ${index}`, created_at: "1970-01-01T00:00:00.001Z", ...OWN_ACCOUNT,
    }));
    render(<WorkspaceSwitcherMenu open workspaces={workspaces} onOpenChange={vi.fn()} />);
    const identity = await screen.findByRole("menuitem", {name: /^Switch workspace:/});
    const avatar = identity.querySelector("[data-account-avatar]");
    expect(avatar?.textContent).toBe("");
    expect(avatar?.querySelector("svg")).toBeTruthy();
    expect(identity.textContent).toContain("Your account");
    await waitFor(() => expect(document.activeElement).toBe(identity));
    await userEvent.setup().keyboard("{ArrowRight}");
    const first = await screen.findByRole("menuitem", { name: "Workspace 0" });
    await waitFor(() => expect(document.activeElement).toBe(first));
    expect(first.tabIndex).toBe(0);
    expect(screen.getByTestId("workspace-list-scroll").contains(first)).toBe(true);
    const user = userEvent.setup();
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Workspace 1" }));
    await user.keyboard("{End}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Create workspace" }));
    await user.keyboard("{Home}");
    expect(document.activeElement).toBe(first);
  });

  it("focuses Create workspace when the account has no workspace to select", async () => {
    pathname.mockReturnValue("/settings/security");
    render(<WorkspaceSwitcherMenu open workspaces={[]} onOpenChange={vi.fn()} />);
    const identity = await screen.findByRole("menuitem", {name: /^Switch workspace:/});
    await waitFor(() => expect(document.activeElement).toBe(identity));
    await userEvent.setup().keyboard("{ArrowRight}");
    const create = await screen.findByRole("menuitem", { name: "Create workspace" });
    await waitFor(() => expect(document.activeElement).toBe(create));
    expect(create.tabIndex).toBe(0);
  });

  it("does not jump to the first workspace on pointer leave and restores entry focus on reopening", async () => {
    const workspaces = Array.from({ length: 32 }, (_, index) => ({
      id: `ws_${index}`, name: `Workspace ${index}`, created_at: "1970-01-01T00:00:00.001Z", ...OWN_ACCOUNT,
    }));
    const onOpenChange = vi.fn();
    const view = render(<WorkspaceSwitcherMenu open workspaces={workspaces} onOpenChange={onOpenChange} />);
    const identity = await screen.findByRole("menuitem", {name: /^Switch workspace:/});
    await waitFor(() => expect(document.activeElement).toBe(identity));
    await userEvent.setup().keyboard("{ArrowRight}");
    const first = await screen.findByRole("menuitem", { name: "Workspace 0" });
    await waitFor(() => expect(document.activeElement).toBe(first));
    const user = userEvent.setup();
    const later = screen.getByRole("menuitem", { name: "Workspace 28" });
    await user.hover(later);
    await waitFor(() => expect(document.activeElement).toBe(later));
    await user.unhover(later);
    expect(document.activeElement?.getAttribute("role")).toBe("menu");

    view.rerender(<WorkspaceSwitcherMenu open={false} workspaces={workspaces} onOpenChange={onOpenChange} />);
    await waitFor(() => expect(screen.queryAllByRole("menu")).toHaveLength(0));
    view.rerender(<WorkspaceSwitcherMenu open workspaces={workspaces} onOpenChange={onOpenChange} />);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("menuitem", {name: /^Switch workspace:/})));
    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Workspace 0" })));
  });
});
