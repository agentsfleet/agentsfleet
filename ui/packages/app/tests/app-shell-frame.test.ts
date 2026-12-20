import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";

const TOAST_FADE_MS = 240;

const mocks = vi.hoisted(() => ({
  trackNavigationClicked: vi.fn(),
  setAnalyticsContext: vi.fn(),
  useUser: vi.fn(),
  usePathname: vi.fn(),
}));

vi.mock("@/lib/analytics/posthog", () => ({
  trackAppEvent: vi.fn(),
  trackNavigationClicked: mocks.trackNavigationClicked,
  setAnalyticsContext: mocks.setAnalyticsContext,
  captureProductEvent: vi.fn(),
}));
vi.mock("@clerk/nextjs", () => ({
  SignIn: () => null,
  SignUp: () => null,
  SignOutButton: ({ children }: { children: React.ReactNode }) => children,
  UserProfile: () => null,
  UserButton: () => React.createElement("div"),
  useUser: mocks.useUser,
  ClerkProvider: ({ children }: { children: React.ReactNode }) =>
    React.createElement(React.Fragment, null, children),
  useAuth: () => ({ getToken: async () => "token_stub" }),
}));
vi.mock("next/navigation", () => ({
  useSearchParams: () => new URLSearchParams(),
  usePathname: mocks.usePathname,
  useRouter: () => ({ push: vi.fn(), refresh: vi.fn() }),
}));
vi.mock("next/link", () => ({
  default: ({
    children,
    ...props
  }: React.PropsWithChildren<React.AnchorHTMLAttributes<HTMLAnchorElement>>) =>
    React.createElement("a", props, children),
}));

beforeEach(() => {
  mocks.useUser.mockReset();
  mocks.useUser.mockReturnValue({ user: null, isLoaded: true, isSignedIn: false });
  mocks.usePathname.mockReset();
  mocks.trackNavigationClicked.mockReset();
  mocks.setAnalyticsContext.mockReset();
  mocks.usePathname.mockReturnValue("/workspaces");
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("resolveActiveHref — single active winner", () => {
  it("returns the longest href that prefixes the path, so a nested route never lights a sibling", async () => {
    const { resolveActiveHref } = await import("../components/layout/SidebarNavigation");
    // The invariant that guards against a future nav pair where one path
    // prefixes another: the deeper route lights only its own href.
    expect(
      resolveActiveHref(["/w/1/settings", "/w/1/settings/models"], "/w/1/settings/models"),
    ).toBe("/w/1/settings/models");
    // A resource-detail route collapses onto its section href.
    expect(resolveActiveHref(["/w/1/fleets"], "/w/1/fleets/abc")).toBe("/w/1/fleets");
    // Exact match on a plain sibling.
    expect(resolveActiveHref(["/w/1/fleets", "/w/1/turns"], "/w/1/turns")).toBe("/w/1/turns");
    // Entry-redirect stubs never win, and an unmatched path lights nothing.
    expect(resolveActiveHref(["/", ""], "/")).toBe("");
    expect(resolveActiveHref(["/w/1/fleets"], "/unmatched")).toBe("");
  });
});

describe("app shell frame", () => {
  it("keeps home, signal mark, and fleet entrances in the persistent rail and tracks nav clicks", async () => {
    const { ShellFrame: Shell } = await import("../components/layout/ShellFrame");
    mocks.usePathname.mockReturnValue("/w/ws_1/fleets");
    const user = userEvent.setup();
    const { container } = render(
      React.createElement(Shell, null, React.createElement("div", null, "Route content")),
    );
    const aside = container.querySelector("aside");
    expect(aside?.contains(screen.getByRole("link", { name: "agentsfleet home" }))).toBe(true);
    expect(screen.getAllByRole("link", { name: "New fleet" }).some((link) => aside?.contains(link))).toBe(true);
    expect(screen.getByRole("main").textContent).toContain("Route content");
    expect(container.innerHTML).toContain('data-brand-mark="signal"');
    expect(container.innerHTML).toContain("agentsfleet");
    expect(container.innerHTML).toContain("Workspace and account menu");
    expect(container.innerHTML).not.toContain('href="/w/ws_1/settings/models"');

    await user.click(screen.getAllByRole("link", { name: "New fleet" })[0]!);
    expect(mocks.trackNavigationClicked).toHaveBeenCalled();
  });

  it("clears the workspace toast fade timer when the shell unmounts", async () => {
    const { ShellFrame: Shell } = await import("../components/layout/ShellFrame");
    const setTimeoutSpy = vi.spyOn(globalThis, "setTimeout");
    const clearTimeoutSpy = vi.spyOn(globalThis, "clearTimeout");
    try {
      const { unmount } = render(
        React.createElement(Shell, null, React.createElement("div", null, "content")),
      );
      const fadeTimerIndex = setTimeoutSpy.mock.calls.findIndex(
        ([, delay]) => delay === TOAST_FADE_MS,
      );

      expect(screen.getByTestId("workspace-toast")).toBeDefined();
      expect(fadeTimerIndex).toBeGreaterThanOrEqual(0);
      const fadeTimer = setTimeoutSpy.mock.results[fadeTimerIndex]!.value;
      unmount();
      expect(clearTimeoutSpy).toHaveBeenCalledWith(fadeTimer);
    } finally {
      clearTimeoutSpy.mockRestore();
      setTimeoutSpy.mockRestore();
    }
  });

  it("test_navigation_does_not_duplicate_live_subscriptions", async () => {
    const { ShellFrame: Shell } = await import("../components/layout/ShellFrame");
    mocks.usePathname.mockReturnValue("/w/ws_1");
    const workspaces = [
      { id: "ws_1", name: "Alpha", created_at: "1970-01-01T00:00:00.001Z", ...OWN_ACCOUNT },
      { id: "ws_2", name: "Beta", created_at: "1970-01-01T00:00:00.002Z", ...OWN_ACCOUNT },
    ];
    const { rerender } = render(
      React.createElement(Shell, { workspaces } as never, React.createElement("div", null, "content")),
    );
    expect(mocks.setAnalyticsContext).toHaveBeenCalledWith({ workspaceId: "ws_1", workspaceCount: 2 });
    rerender(
      React.createElement(
        Shell,
        { workspaces: workspaces.map((w) => ({ ...w })) } as never,
        React.createElement("div", null, "next route content"),
      ),
    );
    expect(mocks.setAnalyticsContext).toHaveBeenCalledTimes(1);
  });
});
