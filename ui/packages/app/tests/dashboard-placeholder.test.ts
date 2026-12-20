import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { mockAuthOnce as mockAuth, resetCommonMocks } from "./helpers/dashboard-mocks";

const listWorkspaceTurnsMock = vi.hoisted(() => vi.fn());

// Common dashboard mock harness — see tests/helpers/dashboard-mocks.tsx.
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
vi.mock("@/lib/api/turns", () => ({
  listWorkspaceTurns: listWorkspaceTurnsMock,
}));

beforeEach(() => {
  vi.clearAllMocks();
  resetCommonMocks({ pathname: "/w/ws_1" });
  listWorkspaceTurnsMock.mockResolvedValue({ items: [], next_cursor: null });
});
afterEach(() => {
  cleanup();
});

describe("dashboard route boundaries", () => {
  it("the old workspace security page redirects to account Security when authenticated", async () => {
    mockAuth({ token: "tkn" });
    const { default: Page } =
      await import("../app/(dashboard)/w/[workspaceId]/settings/security/page");
    await expect(Page({ params: Promise.resolve({ workspaceId: "ws_1" }) })).rejects.toThrow("redirect:/settings/security");
  });

  it("settings security page redirects to /sign-in when no token", async () => {
    mockAuth({ token: null });
    const { default: Page } =
      await import("../app/(dashboard)/w/[workspaceId]/settings/security/page");
    await expect(
      Page({ params: Promise.resolve({ workspaceId: "ws_1" }) }),
    ).rejects.toThrow("redirect:/sign-in");
  });

  it("turns page redirects to /sign-in when no token", async () => {
    mockAuth({ token: null });
    const { default: Page } =
      await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    await expect(
      Page({ params: Promise.resolve({ workspaceId: "ws_1" }) }),
    ).rejects.toThrow("redirect:/sign-in");
  });

  it("turns page shows the shared loader before data", async () => {
    mockAuth({ token: "token_abc" });
    const { default: Page } =
      await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    const m = renderToStaticMarkup(
      await Page({ params: Promise.resolve({ workspaceId: "ws_1" }) }),
    );
    expect(m).not.toContain("<h1");
    expect(m).toContain('aria-label="Loading page"');
    expect(m).toContain("guffy-loader");
    expect(m).not.toContain("No activity yet"); // data not yet resolved
  });

  it("TurnsData returns null when the token is missing", async () => {
    mockAuth({ token: null });
    const { TurnsData } =
      await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    expect(await TurnsData({ workspaceId: "ws_1" })).toBeNull();
  });

  it("turns page renders Workspace activity section with TurnsList", async () => {
    // TurnsData reads `workspaceId` from the route param (its prop); the
    // `[workspaceId]` layout guards workspace membership.
    mockAuth({ token: "token_abc" });
    listWorkspaceTurnsMock.mockResolvedValue({ items: [], next_cursor: null });
    const { TurnsData } =
      await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    const { WORKSPACE_TURNS_LABEL } =
      await import("../components/domain/turns/TurnsList");
    const m = renderToStaticMarkup(await TurnsData({ workspaceId: "ws_1" }));
    // The page's landmark region and the turns table caption share one name —
    // this pin keeps the page's aria-label from drifting off the constant.
    expect(m).toContain(`aria-label="${WORKSPACE_TURNS_LABEL}"`);
  });

  it("turns page preserves failed reads instead of reporting no activity", async () => {
    mockAuth({ token: "token_abc" });
    listWorkspaceTurnsMock.mockRejectedValue(new Error("boom"));
    const { TurnsData } =
      await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    await expect(TurnsData({ workspaceId: "ws_1" })).rejects.toThrow("boom");
  });

  it("turns page reads the cursor and page size from the URL", async () => {
    mockAuth({ token: "token_abc" });
    listWorkspaceTurnsMock.mockResolvedValue({ items: [], next_cursor: null });
    const mod = await import("../app/(dashboard)/w/[workspaceId]/turns/page");
    // The default page awaits searchParams and derives the cursor (the URL
    // branch); TurnsData receives it and asks the API for that page.
    renderToStaticMarkup(
      await mod.default({
        params: Promise.resolve({ workspaceId: "ws_1" }),
        searchParams: Promise.resolve({ c: "tok_1", cps: "50", ps: "50" }),
      }),
    );
    renderToStaticMarkup(
      await mod.TurnsData({
        workspaceId: "ws_1",
        cursor: "tok_1",
        pageSize: 50,
      }),
    );
    expect(listWorkspaceTurnsMock).toHaveBeenLastCalledWith(
      "ws_1",
      "token_abc",
      expect.objectContaining({ cursor: "tok_1", limit: 50 }),
    );
  });

  it("models & keys settings page redirects to /sign-in when no token", async () => {
    mockAuth({ token: null });
    const { default: Page } =
      await import("../app/(dashboard)/w/[workspaceId]/settings/models/page");
    await expect(
      Page({ params: Promise.resolve({ workspaceId: "ws_1" }) }),
    ).rejects.toThrow("redirect:/sign-in");
  });

  it("billing settings page redirects to /sign-in when no token", async () => {
    mockAuth({ token: null });
    const { default: Page } =
      await import("../app/(dashboard)/settings/billing/page");
    await expect(Page()).rejects.toThrow("redirect:/sign-in");
  });
});
