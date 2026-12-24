import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";

// Post-Stage-1: dashboard pages call `auth().getToken()` directly from
// `@clerk/nextjs/server` — no `lib/auth/server.ts` indirection. Tests mock
// `auth` directly and feed `getToken` / `sessionClaims` / `userId` via
// per-case overrides.

const authMock = vi.fn();

vi.mock("@clerk/nextjs/server", () => ({
  auth: authMock,
}));

// ── DashboardLayout — null token + catch branch ─────────────────────────

describe("DashboardLayout edge branches", () => {
  beforeEach(() => {
    vi.resetModules();
    authMock.mockReset();
  });

  it("falls back to empty list + null active when there is no token", async () => {
    authMock.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(null) });
    vi.doMock("@/lib/workspace", () => ({
      listTenantWorkspacesCached: vi.fn(),
    }));
    vi.doMock("@/components/layout/ShellFrame", () => ({
      ShellFrame: ({ workspaces, children }: {
        workspaces: unknown[]; children: React.ReactNode;
      }) => React.createElement("div", {
        "data-ws-count": String((workspaces ?? []).length),
      }, children),
    }));
    const { default: DashboardLayout } = await import("../app/(dashboard)/layout");
    const markup = renderToStaticMarkup(
      await DashboardLayout({ children: React.createElement("span", null, "x") }),
    );
    expect(markup).toContain('data-ws-count="0"');
  });

  it("recovers via catch when listTenantWorkspacesCached rejects", async () => {
    authMock.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("tkn") });
    vi.doMock("@/lib/workspace", () => ({
      listTenantWorkspacesCached: vi.fn().mockRejectedValue(new Error("api-down")),
    }));
    vi.doMock("@/lib/api/tenant_billing", () => ({
      getTenantBillingCached: vi.fn().mockResolvedValue({
        // pin test: literal is the contract
        balance_nanos: "1000000000",
        is_exhausted: false,
        exhausted_at: null,
        updated_at: "1970-01-01T00:00:00.001Z",
      }),
    }));
    vi.doMock("@/components/layout/ShellFrame", () => ({
      ShellFrame: ({ workspaces, children }: {
        workspaces: unknown[]; children: React.ReactNode;
      }) => React.createElement("div", {
        "data-ws-count": String((workspaces ?? []).length),
      }, children),
    }));
    const { default: DashboardLayout } = await import("../app/(dashboard)/layout");
    const markup = renderToStaticMarkup(
      await DashboardLayout({ children: React.createElement("span", null, "ok") }),
    );
    expect(markup).toContain('data-ws-count="0"');
    expect(markup).toContain("ok");
  });

  it("renders the shell without a balance when the billing read fails", async () => {
    // The header's credits figure must never take the whole dashboard down
    // with it: a billing outage costs the figure, not the shell.
    authMock.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("tkn") });
    vi.doMock("@/lib/workspace", () => ({
      listTenantWorkspacesCached: vi.fn().mockResolvedValue({ items: [], total: 0 }),
    }));
    vi.doMock("@/lib/api/tenant_billing", () => ({
      getTenantBillingCached: vi.fn().mockRejectedValue(new Error("billing-down")),
    }));
    const balance = vi.fn();
    vi.doMock("@/components/layout/ShellFrame", () => ({
      ShellFrame: ({ billing, children }: { billing: unknown; children: React.ReactNode }) => {
        balance(billing);
        return children;
      },
    }));
    const { default: DashboardLayout } = await import("../app/(dashboard)/layout");
    const markup = renderToStaticMarkup(
      await DashboardLayout({ children: React.createElement("span", null, "ok") }),
    );
    expect(balance).toHaveBeenCalledOnce();
    expect(await balance.mock.calls[0]![0]).toBeNull();
    expect(markup).toContain("ok");
  });
});

afterEach(() => {
  cleanup();
});
