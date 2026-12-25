import type { ReactNode } from "react";
import type { TenantWorkspace } from "../lib/api/workspaces";
import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { ACCOUNT_ROLE } from "../lib/api/workspaces-types";

const mocks = vi.hoisted(() => ({
  pathname: "/w/ws_alpha/fleets",
  auth: { isLoaded: false, isSignedIn: true, userId: "user_1" },
  setAnalyticsContext: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  usePathname: () => mocks.pathname,
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
}));
vi.mock("@/lib/auth/client", () => ({
  useCurrentUser: () => mocks.auth,
  AuthSignOutButton: ({ children }: { children: ReactNode }) => children,
}));
vi.mock("@/lib/analytics/posthog", () => ({
  setAnalyticsContext: mocks.setAnalyticsContext,
  trackNavigationClicked: vi.fn(),
}));

import { DesktopSidebarNavigation } from "../components/layout/SidebarNavigation";

const WORKSPACES: TenantWorkspace[] = [
  {
    id: "ws_alpha",
    name: "Alpha",
    created_at: "2026-12-25T00:00:00.000Z",
    account: { tenant_id: "ten_1", owner_name: "Acme" },
    role: ACCOUNT_ROLE.owner,
  },
];

beforeEach(() => {
  mocks.auth = { isLoaded: false, isSignedIn: true, userId: "user_1" };
  mocks.setAnalyticsContext.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("DesktopSidebarNavigation analytics context hydration", () => {
  it("defers setAnalyticsContext until auth isLoaded and isSignedIn are true", () => {
    const { rerender } = render(
      React.createElement(DesktopSidebarNavigation, { workspaces: WORKSPACES }),
    );
    expect(mocks.setAnalyticsContext).not.toHaveBeenCalled();

    mocks.auth = { isLoaded: true, isSignedIn: false, userId: "user_1" };
    rerender(React.createElement(DesktopSidebarNavigation, { workspaces: WORKSPACES }));
    expect(mocks.setAnalyticsContext).not.toHaveBeenCalled();

    mocks.auth = { isLoaded: true, isSignedIn: true, userId: "user_1" };
    rerender(React.createElement(DesktopSidebarNavigation, { workspaces: WORKSPACES }));
    expect(mocks.setAnalyticsContext).toHaveBeenCalledExactlyOnceWith({
      workspaceId: "ws_alpha",
      workspaceCount: 1,
    });
  });
});
