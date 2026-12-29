import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ApiError } from "@/lib/api/errors";
import { ERROR_CODE } from "@/lib/errors";

// Entry redirect + ownership guard. The URL workspaceId is a UX selector; the
// ownership guard is defence-in-depth on top of the real security boundary
// (`ownsWithinTenant`, server-side, per backend call).

const notFound = vi.fn(() => {
  throw new Error("notFound");
});
const redirect = vi.fn((path: string) => {
  throw new Error(`redirect:${path}`);
});
const auth = vi.fn();
const listTenantWorkspacesCached = vi.fn();
// The entry redirect reads ONE page (`limit=1`); the switcher's full walk is a
// different call on a different surface, so the two are mocked separately.
const firstTenantWorkspace = vi.fn();
const defaultFleetPath = vi.fn(async (id: string) => `/w/${id}/fleets/new`);
vi.mock("@/lib/api/fleets", () => ({ defaultFleetPath }));
vi.mock("@/app/(dashboard)/layout", () => ({ default: ({children}: {children: React.ReactNode}) => children }));

vi.mock("next/navigation", () => ({ notFound, redirect, useRouter: () => ({ refresh: vi.fn() }) }));
vi.mock("@clerk/nextjs/server", () => ({ auth }));
vi.mock("@/lib/workspace", () => ({ listTenantWorkspacesCached }));
vi.mock("@/lib/api/workspaces", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api/workspaces")>()),
  firstTenantWorkspace,
}));
// The zero-workspace entry state is a client island — stub it so the server
// component test stays synchronous and doesn't pull the dynamic dialog chunk.
vi.mock("@/components/layout/NoWorkspaceEmptyState", () => ({
  default: () =>
    React.createElement("div", { "data-testid": "no-workspace-empty-state" }),
}));

// The account-opening wait screen renders for real, so the page test proves
// which screen it chose by that screen's own title. It reads the signed-in user
// through Clerk's client hook, faked at the SDK boundary; nothing here runs its
// polling, because static markup runs no effects.
vi.mock("@clerk/nextjs", () => ({
  ClerkProvider: ({ children }: { children: React.ReactNode }) => children,
  SignIn: () => null,
  SignUp: () => null,
  useSession: () => ({ isLoaded: false, isSignedIn: false, session: null }),
}));

// The page title of the screen a new account waits on.
const SETUP_TITLE = "Setting up your workspace";

const OWNED = {
  items: [
    { id: "ws_first", name: "Alpha", created_at: "1970-01-01T00:00:00Z" },
    { id: "ws_second", name: "Beta", created_at: "1970-01-01T00:00:00.001Z" },
  ],
  total: 2,
};

beforeEach(() => {
  vi.clearAllMocks();
  auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("tok_1") });
});
afterEach(() => {
  vi.clearAllMocks();
});

// ── Ownership guard: un-owned/invalid id → notFound (Invariant 1) ────────────
describe("workspace ownership guard layout", () => {
  async function importLayout() {
    return (await import("../app/(dashboard)/w/[workspaceId]/layout")).default;
  }

  it("test_unowned_workspace_notfound: an un-owned id renders notFound, never another workspace's data", async () => {
    listTenantWorkspacesCached.mockResolvedValue(OWNED);
    const Layout = await importLayout();
    await expect(
      Layout({
        children: React.createElement("div", { "data-testid": "child" }),
        params: Promise.resolve({ workspaceId: "ws_not_mine" }),
      }),
    ).rejects.toThrow("notFound");
    expect(notFound).toHaveBeenCalledOnce();
  });

  it("renders children for an owned workspace id (no notFound)", async () => {
    listTenantWorkspacesCached.mockResolvedValue(OWNED);
    const Layout = await importLayout();
    const el = await Layout({
      children: React.createElement("div", null, "workspace content"),
      params: Promise.resolve({ workspaceId: "ws_first" }),
    });
    const markup = renderToStaticMarkup(el as React.ReactElement);
    expect(markup).toContain("workspace content");
    expect(notFound).not.toHaveBeenCalled();
  });

  it("a deleted/stale id (empty owned list) → notFound, not a crash", async () => {
    listTenantWorkspacesCached.mockResolvedValue({ items: [], total: 0 });
    const Layout = await importLayout();
    await expect(
      Layout({
        children: React.createElement("div"),
        params: Promise.resolve({ workspaceId: "ws_ghost" }),
      }),
    ).rejects.toThrow("notFound");
  });

  it("a transient list-read failure fails OPEN (renders children) — the backend still gates", async () => {
    // The guard is UX/defence-in-depth; blanking a possibly-owned workspace to a
    // hard 404 on a list-endpoint blip is worse than letting `ownsWithinTenant`
    // gate the actual data calls. So a list error must NOT notFound.
    listTenantWorkspacesCached.mockRejectedValue(
      new Error("list endpoint down"),
    );
    const Layout = await importLayout();
    const el = await Layout({
      children: React.createElement("div", null, "still renders"),
      params: Promise.resolve({ workspaceId: "ws_first" }),
    });
    const markup = renderToStaticMarkup(el as React.ReactElement);
    expect(markup).toContain("still renders");
    expect(notFound).not.toHaveBeenCalled();
  });

  it("a miss in the complete cursor walk cannot fail open from a stale total", async () => {
    listTenantWorkspacesCached.mockResolvedValue({
      items: OWNED.items,
      total: OWNED.items.length + 1,
    });
    const Layout = await importLayout();
    await expect(
      Layout({
        children: React.createElement("div", null, "complete result"),
        params: Promise.resolve({ workspaceId: "ws_omitted" }),
      }),
    ).rejects.toThrow("notFound");
    expect(notFound).toHaveBeenCalledOnce();
  });

  it("redirects to /sign-in without a token", async () => {
    auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(null) });
    const Layout = await importLayout();
    await expect(
      Layout({
        children: React.createElement("div"),
        params: Promise.resolve({ workspaceId: "ws_first" }),
      }),
    ).rejects.toThrow("redirect:/sign-in");
    expect(notFound).not.toHaveBeenCalled();
  });
});

// ── Entry redirect + zero-workspace empty state ──────────────────────────────
describe("dashboard entry page", () => {
  async function importEntry() {
    return (await import("../app/(entry)/page")).default;
  }

  it("resolves fleet conversations in the first owned workspace", async () => {
    firstTenantWorkspace.mockResolvedValue(OWNED.items[0]);
    const Page = await importEntry();
    await expect(Page()).rejects.toThrow("redirect:/w/ws_first/fleets/new");
    expect(defaultFleetPath).toHaveBeenCalledWith("ws_first", "tok_1", expect.any(AbortSignal));
    expect(listTenantWorkspacesCached).not.toHaveBeenCalled();
  });

  it("test_no_workspace_empty_state: zero workspaces → create-workspace empty state, no throw", async () => {
    firstTenantWorkspace.mockResolvedValue(null);
    const Page = await importEntry();
    const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
    expect(markup).toContain("no-workspace-empty-state");
    expect(redirect).not.toHaveBeenCalledWith(expect.stringMatching(/^\/w\//));
  });

  it("a transient list failure propagates (does NOT render the create-first empty state)", async () => {
    // Symmetric with the guard's fail-open: an operator who owns workspaces must
    // never be shown "create a workspace" on a blip (→ duplicate). The error
    // propagates to (dashboard)/error.tsx instead.
    firstTenantWorkspace.mockRejectedValue(new Error("list endpoint down"));
    const Page = await importEntry();
    await expect(Page()).rejects.toThrow("list endpoint down");
  });

  // A fresh signup reaches `/` with a token minted before the webhook wrote its
  // tenant and scopes back to Clerk, so the scope gate refuses it.
  const scopeRefusal = () =>
    new ApiError("insufficient scope", 403, ERROR_CODE.INSUFFICIENT_SCOPE);
  const signedInWith = (sessionClaims: Record<string, unknown> | null) =>
    auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue("tok_1"), sessionClaims });

  it("test_account_still_opening_waits: a scope refusal on a token with no tenant renders the setup screen", async () => {
    signedInWith({ sub: "user_new", scopes: "" });
    firstTenantWorkspace.mockRejectedValue(scopeRefusal());
    const Page = await importEntry();
    const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
    expect(markup).toContain(SETUP_TITLE);
    expect(markup).not.toContain("no-workspace-empty-state");
  });

  // The first request of a new account: the daemon refuses a session token with
  // no tenant claim at authentication, before the scope gate.
  const tenantlessRefusal = () =>
    new ApiError("invalid or missing token", 401, ERROR_CODE.AUTH_UNAUTHORIZED);

  it("test_account_still_opening_waits_on_authentication: a tenantless token refused at authentication renders the setup screen", async () => {
    signedInWith({ sub: "user_new" });
    firstTenantWorkspace.mockRejectedValue(tenantlessRefusal());
    const Page = await importEntry();
    const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
    expect(markup).toContain(SETUP_TITLE);
    expect(markup).not.toContain("no-workspace-empty-state");
  });

  it("keeps the error boundary when the rejected token has no session identifier", async () => {
    const Page = await importEntry();
    for (const sid of [undefined, ""]) {
      signedInWith({ sub: "user_old", sid, metadata: { tenant_id: "tenant_1" } });
      firstTenantWorkspace.mockRejectedValue(tenantlessRefusal());
      await expect(Page()).rejects.toThrow("invalid or missing token");
    }
  });

  it("a scope refusal on a token that carries a tenant propagates: waiting never brings a scope an operator removed", async () => {
    for (const sessionClaims of [
      { sub: "user_narrowed", metadata: { tenant_id: "tenant_1" } },
      { sub: "user_narrowed", tenant_id: "tenant_1" },
    ]) {
      signedInWith(sessionClaims);
      firstTenantWorkspace.mockRejectedValue(scopeRefusal());
      const Page = await importEntry();
      await expect(Page()).rejects.toThrow("insufficient scope");
    }
  });

  it("a refusal with unreadable claims, or any other refusal, propagates rather than waiting", async () => {
    signedInWith(null);
    firstTenantWorkspace.mockRejectedValue(scopeRefusal());
    const Page = await importEntry();
    await expect(Page()).rejects.toThrow("insufficient scope");

    signedInWith({ sub: "user_new" });
    firstTenantWorkspace.mockRejectedValue(new ApiError("down", 503, "UZ-AUTH-004"));
    await expect(Page()).rejects.toThrow("down");
  });

  // A tenant the daemon cannot use is no tenant: it reads the same claim, so a
  // token whose tenant is empty, mistyped or buried under a metadata that is not
  // an object is still waiting for the webhook's writeback.
  it.each([
    { sub: "user_new", tenant_id: "" },
    { sub: "user_new", tenant_id: 7 },
    { sub: "user_new", metadata: { tenant_id: "" } },
    { sub: "user_new", metadata: { tenant_id: 7 } },
    { sub: "user_new", metadata: "tenant_1" },
    { sub: "user_new", metadata: 7 },
    { sub: "user_new", metadata: null },
  ])("a scope refusal on a token whose tenant is unusable still waits: %j", async (sessionClaims) => {
    signedInWith(sessionClaims);
    firstTenantWorkspace.mockRejectedValue(scopeRefusal());
    const Page = await importEntry();
    const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
    expect(markup).toContain(SETUP_TITLE);
  });

  // The first-signup race, every way a new account's token can look before the
  // writeback lands, against both refusals the daemon can answer it with.
  it.each([
    ["no tenant at all", { sub: "user_new" }],
    ["owner scopes not yet written", { sub: "user_new", scopes: "" }],
    ["empty tenant", { sub: "user_new", tenant_id: "" }],
    ["metadata without a tenant", { sub: "user_new", metadata: {} }],
    ["metadata tenant empty", { sub: "user_new", metadata: { tenant_id: "" } }],
    ["metadata not an object", { sub: "user_new", metadata: "tenant_1" }],
  ])("a new account (%s) waits on either refusal instead of crashing", async (_case, sessionClaims) => {
    for (const refusal of [tenantlessRefusal(), scopeRefusal()]) {
      signedInWith(sessionClaims);
      firstTenantWorkspace.mockRejectedValue(refusal);
      const Page = await importEntry();
      const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
      expect(markup).toContain(SETUP_TITLE);
    }
  });

  it("once the writeback lands, the next read redirects to the new workspace", async () => {
    signedInWith({ sub: "user_new" });
    firstTenantWorkspace.mockRejectedValueOnce(tenantlessRefusal());
    const Page = await importEntry();
    expect(renderToStaticMarkup((await Page()) as React.ReactElement)).toContain(SETUP_TITLE);

    signedInWith({ sub: "user_new", metadata: { tenant_id: "tenant_new" } });
    firstTenantWorkspace.mockResolvedValueOnce({ id: "ws_new", role: "owner" });
    await expect(Page()).rejects.toThrow(/^redirect:\/w\/ws_new\//);
  });

  it("an expired or unavailable refusal of a tenantless token propagates: waiting cannot mint around it", async () => {
    for (const refusal of [
      new ApiError("token expired", 401, "UZ-AUTH-003"),
      new ApiError("provider unavailable", 503, "UZ-AUTH-004"),
    ]) {
      signedInWith({ sub: "user_new" });
      firstTenantWorkspace.mockRejectedValue(refusal);
      const Page = await importEntry();
      await expect(Page()).rejects.toThrow(refusal.message);
    }
  });

  it("reads the top-level tenant before the nested one, as the daemon does", async () => {
    // A usable top-level tenant ends the wait whatever sits under `metadata`.
    signedInWith({ sub: "user_new", tenant_id: "tenant_1", metadata: { tenant_id: "" } });
    firstTenantWorkspace.mockRejectedValue(scopeRefusal());
    const Page = await importEntry();
    await expect(Page()).rejects.toThrow("insufficient scope");

    // An empty top-level tenant shadows a usable nested one: the daemon reads
    // the top level first and finds no tenant, so the token is still waiting.
    signedInWith({ sub: "user_new", tenant_id: "", metadata: { tenant_id: "tenant_1" } });
    const markup = renderToStaticMarkup((await Page()) as React.ReactElement);
    expect(markup).toContain(SETUP_TITLE);
  });

  it("redirects to /sign-in without a token", async () => {
    auth.mockResolvedValue({ getToken: vi.fn().mockResolvedValue(null) });
    const Page = await importEntry();
    await expect(Page()).rejects.toThrow("redirect:/sign-in");
  });
});
