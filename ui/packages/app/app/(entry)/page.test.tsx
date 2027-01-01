// @vitest-environment node
// The page is a Server Component: in Node the API client takes the absolute
// API origin, as it does on the server, not the browser's `/backend` proxy.
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { renderToStaticMarkup } from "react-dom/server";
import { AuthProvider } from "@/lib/auth/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import NoWorkspaceEmptyState from "@/components/layout/NoWorkspaceEmptyState";
import { ApiError } from "@/lib/api/errors";
import { ACCOUNT_ROLE } from "@/lib/api/workspaces-types";
import { ERROR_CODE } from "@/lib/errors";
import { workspacePath } from "@/lib/workspace-routes";
import { FLEET_DETAIL } from "@/tests/helpers/fleet-fixtures";
import { AccountSetup } from "./AccountSetup";
import { RejectedSession } from "@/components/layout/RejectedSession";
import DashboardLayout from "../(dashboard)/layout";
import FleetsPage from "./w/[workspaceId]/fleets/page";
import DashboardIndexPage from "./page";

// The dashboard entry decides, from one refused request, whether a new
// account is still opening: Clerk has the person, but the daemon's
// `user.created` handler has not yet written the tenant back, so the token
// carries none. Only that case may wait on `AccountSetup`. A rejected session
// that already has a tenant must end before the browser visits sign-in.
//
// Only the boundaries are doubles: Clerk's `auth()` and the network. The page,
// the credential reads, the workspace walk, the API client and Next's
// `redirect` run for real, so a refusal reaches the page the way the daemon's
// problem body produces it.
const clerk = vi.hoisted(() => ({ token: "session-token", claims: {} as Record<string, unknown> }));
vi.mock("@clerk/nextjs/server", () => ({
  auth: () => Promise.resolve({ getToken: () => Promise.resolve(clerk.token), sessionClaims: clerk.claims }),
  reverificationError: () => null,
}));

const TENANT = "01900000-0000-7000-8000-00000000c0de";
const WORKSPACE = "01900000-0000-7000-8000-0000000000a1";
const params = Promise.resolve({ workspaceId: WORKSPACE, id: FLEET_DETAIL.id });
/** A session token minted before signup's writeback: no tenant yet. */
const OPENING_CLAIMS = { sub: "user_opening" };
/** The same person's token after the writeback, as the session template projects it. */
const OPENED_CLAIMS = { sub: "user_opened", sid: "sess_opened", metadata: { tenant_id: TENANT } };
const OWNED_WORKSPACE = {
  id: WORKSPACE,
  name: "Support triage",
  created_at: "2026-11-18T13:00:00Z",
  account: { tenant_id: TENANT, owner_name: "Fixture Owner" },
  role: ACCOUNT_ROLE.owner,
};
const INVITED_WORKSPACE = {
  id: "01900000-0000-7000-8000-0000000000b1",
  name: "Team",
  created_at: "2026-11-17T13:00:00Z",
  account: { tenant_id: "01900000-0000-7000-8000-00000000c0df", owner_name: "Inviter" },
  role: ACCOUNT_ROLE.member,
};
const NEXT_PAGE = `${INVITED_WORKSPACE.created_at}:${INVITED_WORKSPACE.id}`;

const network = vi.fn<typeof fetch>();

/** The daemon's problem body for a refused request. */
function problem(status: number, code: string): Response {
  return new Response(JSON.stringify({ type: `https://docs.agentsfleet.net/errors/${code}`, title: "Refused", status, error_code: code }), {
    status,
    headers: { "content-type": "application/problem+json" },
  });
}

/** One page of `GET /v1/tenants/me/workspaces`. */
function workspacePage(items: readonly unknown[], next_cursor: string | null = null): Response {
  return new Response(JSON.stringify({ items, tenant_id: TENANT, total: null, next_cursor }), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

/** The destination Next's `redirect` encodes in the error it throws: `NEXT_REDIRECT;<type>;<url>;<status>;`. */
function redirectTarget(thrown: unknown): string | null {
  if (typeof thrown !== "object" || thrown === null || !("digest" in thrown) || typeof thrown.digest !== "string") return null;
  const parts = thrown.digest.split(";");
  return parts[0] === "NEXT_REDIRECT" ? parts.slice(2, -2).join(";") : null;
}

beforeEach(() => {
  network.mockReset();
  vi.stubGlobal("fetch", network);
  clerk.claims = OPENING_CLAIMS;
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("dashboard entry — an account still opening", () => {
  it.each([
    ["at authentication", 401, ERROR_CODE.AUTH_UNAUTHORIZED],
    ["at the scope gate", 403, ERROR_CODE.INSUFFICIENT_SCOPE],
  ])("waits on account setup when a token with no tenant is refused %s", async (_where, status, code) => {
    network.mockResolvedValueOnce(problem(status, code));
    const entry = await DashboardIndexPage();
    expect(entry.type).toBe(AccountSetup);
  });

  it("ends only the rejected session when Clerk still has the deleted account", async () => {
    clerk.claims = OPENED_CLAIMS;
    network.mockResolvedValueOnce(problem(401, ERROR_CODE.AUTH_UNAUTHORIZED));
    const entry = await DashboardIndexPage();
    expect(entry.type).toBe(RejectedSession);
    expect(entry.props).toEqual({ sessionId: "sess_opened" });
    const publishableKey = "pk_test_" + btoa("clerk.example.test$");
    const router = { back() {}, forward() {}, refresh() {}, push() {}, replace() {}, prefetch() {}, bfcacheId: "/" };
    const html = renderToStaticMarkup(
      <AppRouterContext.Provider value={router}>
        <AuthProvider publishableKey={publishableKey}>{entry}</AuthProvider>
      </AppRouterContext.Provider>,
    );
    expect(html).toContain("Returning to sign-in");
    expect(network).toHaveBeenCalledOnce();
  });

  it.each([
    [403, ERROR_CODE.INSUFFICIENT_SCOPE],
    [403, ERROR_CODE.AUTH_FORBIDDEN],
    [401, "UZ-AUTH-003"],
    [503, "UZ-AUTH-004"],
    [503, ERROR_CODE.AUTH_UNAUTHORIZED],
  ])("keeps an established session on other failures (%i %s)", async (status, code) => {
    clerk.claims = OPENED_CLAIMS;
    network.mockResolvedValueOnce(problem(status, code));
    await expect(DashboardIndexPage()).rejects.toMatchObject({ status, code });
  });

  it("never mistakes an outage for an opening account, even before the tenant lands", async () => {
    network.mockResolvedValueOnce(problem(503, "UZ-INTERNAL-003"));
    await expect(DashboardIndexPage()).rejects.toMatchObject({ status: 503, code: "UZ-INTERNAL-003" });
  });

  it("sends a failure that is not an API answer to the error page, even one that carries an opening code", async () => {
    // The client passes a transport failure through unchanged, so only the
    // page's `ApiError` check keeps this coded failure away from setup.
    const failure = Object.assign(new TypeError("fetch failed"), { code: ERROR_CODE.AUTH_UNAUTHORIZED });
    network.mockRejectedValueOnce(failure);
    const thrown = await DashboardIndexPage().then(() => null, (error: unknown) => error);
    expect(thrown).toBe(failure);
    expect(thrown).not.toBeInstanceOf(ApiError);
  });
});

describe("dashboard entry — an opened account", () => {
  beforeEach(() => {
    clerk.claims = OPENED_CLAIMS;
  });

  it("ends the stale session on a direct dashboard visit even if other shell reads fail", async () => {
    network.mockImplementation(async () => problem(401, ERROR_CODE.AUTH_UNAUTHORIZED));
    const entry = await DashboardLayout({ children: "protected" });
    expect(entry.type).toBe(RejectedSession);
    expect(entry.props).toEqual({ sessionId: "sess_opened" });
  });

  it("checks the account after a refused fleet link before signing out", async () => {
    network.mockResolvedValueOnce(problem(403, ERROR_CODE.AUTH_FORBIDDEN));
    network.mockResolvedValueOnce(problem(401, ERROR_CODE.AUTH_UNAUTHORIZED));
    const entry = await FleetsPage({ params: Promise.resolve({ workspaceId: WORKSPACE }) });
    expect(entry.type).toBe(RejectedSession);
    expect(entry.props).toEqual({ sessionId: "sess_opened" });
  });

  it.each([
    ["workspace guard", async () => (await import("../(dashboard)/w/[workspaceId]/layout")).default({ children: "private", params })],
    ["new fleet", async () => (await import("../(dashboard)/w/[workspaceId]/fleets/new/page")).default({ params })],
    ["fleet detail", async () => (await import("../(dashboard)/w/[workspaceId]/fleets/[id]/page")).default({ params })],
    ["model settings", async () => (await import("../(dashboard)/w/[workspaceId]/settings/models/page")).ModelsRegistryData({ workspaceId: WORKSPACE })],
  ])("ends a deleted session on %s when Next reuses the dashboard layout", async (_name, visit) => {
    network.mockImplementation(async input => {
      const path = new URL(input instanceof Request ? input.url : input.toString()).pathname;
      return path === "/v1/tenants/me/workspaces"
        ? problem(401, ERROR_CODE.AUTH_UNAUTHORIZED)
        : problem(403, ERROR_CODE.AUTH_FORBIDDEN);
    });
    const entry = await visit();
    expect(entry?.type).toBe(RejectedSession);
    expect(entry?.props).toEqual({ sessionId: "sess_opened" });
  });

  it.each([
    { items: [], destination: "fleets/new" },
    { items: [FLEET_DETAIL], destination: `fleets/${FLEET_DETAIL.id}` },
  ])("opens $destination directly with only the two selection reads", async ({ items, destination }) => {
    network.mockResolvedValueOnce(workspacePage([OWNED_WORKSPACE]));
    network.mockResolvedValueOnce(Response.json({ items, total: null, next_cursor: null }));
    const thrown = await DashboardIndexPage().then(() => null, (error: unknown) => error);
    expect(redirectTarget(thrown)).toBe(workspacePath(WORKSPACE, destination));
    expect(network.mock.calls.map(([input]) => {
      const url = new URL(input instanceof Request ? input.url : input.toString());
      return url.pathname + url.search;
    })).toEqual(["/v1/tenants/me/workspaces", `/v1/workspaces/${WORKSPACE}/fleets?limit=1`]);
    for (const [, init] of network.mock.calls) {
      expect(new Headers(init?.headers).get("authorization")).toBe(`Bearer ${clerk.token}`);
    }
  });

  it("reaches the owned workspace when healthy pages and the fleet lookup take longer than one deadline", async () => {
    vi.useFakeTimers();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockImplementation(ms => {
      const controller = new AbortController();
      setTimeout(() => controller.abort(new DOMException("No response", "TimeoutError")), ms);
      return controller.signal;
    });
    try {
      const replies = [
        workspacePage([INVITED_WORKSPACE], NEXT_PAGE),
        workspacePage([OWNED_WORKSPACE]),
        Response.json({items: [FLEET_DETAIL], total: null, next_cursor: null}),
      ];
      network.mockImplementation(async (_url, init) => {
        vi.advanceTimersByTime(16_000);
        init?.signal?.throwIfAborted();
        const response = replies.shift();
        if (!response) throw new Error("Unexpected request");
        return response;
      });
      const thrown = await DashboardIndexPage().catch((error: unknown) => error);
      expect(redirectTarget(thrown)).toBe(workspacePath(WORKSPACE, `fleets/${FLEET_DETAIL.id}`));
      expect(network.mock.calls[1]?.[0]).toContain(`starting_after=${encodeURIComponent(NEXT_PAGE)}`);
      expect(timeout.mock.calls).toEqual([[30_000], [30_000], [30_000]]);
    } finally {
      timeout.mockRestore();
      vi.useRealTimers();
    }
  });

  it("surfaces a lost page and finds the owner on retry without opening the inviter’s workspace", async () => {
    const dropped = new TypeError("Connection reset");
    network.mockResolvedValueOnce(workspacePage([INVITED_WORKSPACE], NEXT_PAGE)).mockRejectedValueOnce(dropped);
    await expect(DashboardIndexPage()).rejects.toBe(dropped);
    expect(network).toHaveBeenCalledTimes(2);
    network.mockResolvedValueOnce(workspacePage([INVITED_WORKSPACE], NEXT_PAGE))
      .mockResolvedValueOnce(workspacePage([OWNED_WORKSPACE]))
      .mockResolvedValueOnce(Response.json({items: [], total: null, next_cursor: null}));
    const thrown = await DashboardIndexPage().catch((error: unknown) => error);
    expect(redirectTarget(thrown)).toBe(workspacePath(WORKSPACE, "fleets/new"));
    expect(network.mock.calls[3]?.[0]).toBe(network.mock.calls[1]?.[0]);
  });

  it.each(["workspace", "next page", "fleet"])("recovers when the %s read never answers", async (step) => {
    const abort = new AbortController();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockReturnValue(abort.signal);
    try {
      if (step === "fleet") network.mockResolvedValueOnce(workspacePage([OWNED_WORKSPACE]));
      if (step === "next page") network.mockResolvedValueOnce(workspacePage([INVITED_WORKSPACE], NEXT_PAGE));
      network.mockImplementationOnce((_url, init) => new Promise((_resolve, reject) => {
        const signal = init?.signal;
        if (!signal) {
          reject(new Error("No deadline"));
          return;
        }
        signal.addEventListener("abort", () => reject(signal.reason), {once: true});
        abort.abort(new DOMException("No response", "TimeoutError"));
      }));
      await expect(DashboardIndexPage()).rejects.toMatchObject({status: 408, code: "TIMEOUT"});
      expect(timeout).toHaveBeenCalledWith(30_000);
      expect(network.mock.calls.every(([, init]) => init?.signal === abort.signal)).toBe(true);
    } finally {
      timeout.mockRestore();
    }
  });

  it("propagates a fleet-list failure to the retry boundary", async () => {
    network.mockResolvedValueOnce(workspacePage([OWNED_WORKSPACE]));
    network.mockResolvedValueOnce(problem(503, "UZ-INTERNAL-003"));
    await expect(DashboardIndexPage()).rejects.toMatchObject({ status: 503 });
  });

  it("shows the create-workspace empty state only for a successful empty list", async () => {
    network.mockResolvedValueOnce(workspacePage([]));
    const entry = await DashboardIndexPage();
    expect(entry.props.children.type).toBe(NoWorkspaceEmptyState);
  });
});
