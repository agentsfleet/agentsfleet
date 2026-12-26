// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { credentialMock, cookieSetMock, fetchMock } = vi.hoisted(() => ({
  credentialMock: vi.fn(),
  cookieSetMock: vi.fn(),
  fetchMock: vi.fn(),
}));

vi.mock("@/lib/auth/credential", () => ({ credential: credentialMock }));
vi.mock("next/headers", () => ({ cookies: async () => ({ set: cookieSetMock }) }));

const APP_ORIGIN = "https://app-dev.agentsfleet.net";
const API_ORIGIN = process.env.NEXT_PUBLIC_API_URL ?? "";
const WORKSPACE_UUID = "0195b4ba-8d3a-7f13-8abc-b00000000001";

async function invoke(provider: string, query: string, headers?: Record<string, string>): Promise<Response> {
  const { GET } = await import("../app/api/connectors/[provider]/start/route");
  return GET(new Request(`${APP_ORIGIN}/api/connectors/${provider}/start${query}`, { headers }), {
    params: Promise.resolve({ provider }),
  });
}

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

describe("GET /api/connectors/[provider]/start", () => {
  it("refuses cross-site navigation attempts with 403 before calling the daemon", async () => {
    const res = await invoke("jira", "?workspace_id=ws_1", { "sec-fetch-site": "cross-site" });
    expect(res.status).toBe(403);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(cookieSetMock).not.toHaveBeenCalled();
  });

  it("rejects invalid provider or malformed workspace_id with 400", async () => {
    for (const query of ["?workspace_id=", "?workspace_id=%20", `?workspace_id=${WORKSPACE_UUID}&workspace_id=${WORKSPACE_UUID}`]) {
      expect((await invoke("github", query)).status).toBe(400);
    }
    expect(credentialMock).not.toHaveBeenCalled();
    expect(cookieSetMock).not.toHaveBeenCalled();
    expect((await invoke("BadProvider", "?workspace_id=ws_1")).status).toBe(400);
    expect((await invoke("jira", "?workspace_id=../evil")).status).toBe(400);
    expect((await invoke("jira", "?workspace_id=550e8400-e29b-41d4-a716-446655440000")).status).toBe(400);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("redirects to /connectors/complete?reason=session when unauthenticated", async () => {
    credentialMock.mockResolvedValueOnce(null);
    const res = await invoke("jira", "", { "sec-fetch-site": "same-origin" });
    expect(res.status).toBe(302);
    const location = res.headers.get("location");
    expect(location).toBeTruthy();
    const loc = new URL(location ?? "");
    expect(loc.pathname).toBe("/connectors/complete");
    expect(loc.searchParams.get("reason")).toBe("session");
    expect(loc.searchParams.get("return_to")).toBe("/settings/apps");
  });

  it("posts directly to daemon with Bearer, W3C traceparent, and AbortSignal, sets return cookie, and redirects 302", async () => {
    credentialMock.mockResolvedValueOnce("tok_1");
    fetchMock.mockResolvedValueOnce(
      Response.json({ install_url: "https://auth.atlassian.com/authorize?state=s1" }, { status: 200 }),
    );
    const res = await invoke("jira", `?workspace_id=${WORKSPACE_UUID}`, { "sec-fetch-site": "same-origin" });
    expect(res.status).toBe(302);
    expect(res.headers.get("location")).toBe("https://auth.atlassian.com/authorize?state=s1");
    expect(fetchMock).toHaveBeenCalledOnce();
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`${API_ORIGIN}/v1/tenants/me/connectors/jira/connect?workspace_id=${WORKSPACE_UUID}`);
    expect(init.method).toBe("POST");
    expect(init.signal).toBeInstanceOf(AbortSignal);
    const headers = init.headers as Record<string, string>;
    expect(headers.Authorization).toBe("Bearer tok_1");
    expect(headers.traceparent).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
    expect(cookieSetMock).toHaveBeenCalledWith(
      "connector_return_jira",
      `/settings/apps?workspace_id=${WORKSPACE_UUID}`,
      expect.objectContaining({ httpOnly: true, sameSite: "lax", path: "/" }),
    );
  });

  it("allows omitting workspace_id for organization-level connect", async () => {
    credentialMock.mockResolvedValueOnce("tok_1");
    fetchMock.mockResolvedValueOnce(
      Response.json({ install_url: "https://github.com/apps/af/installations/new?state=s2" }, { status: 200 }),
    );
    const res = await invoke("github", "", { "sec-fetch-site": "same-origin" });
    expect(res.status).toBe(302);
    const [url] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`${API_ORIGIN}/v1/tenants/me/connectors/github/connect`);
    expect(cookieSetMock).toHaveBeenCalledWith(
      "connector_return_github",
      "/settings/apps",
      expect.objectContaining({ httpOnly: true, sameSite: "lax", path: "/" }),
    );
  });

  it("redirects to /connectors/complete?reason=unavailable on daemon errors", async () => {
    credentialMock.mockResolvedValueOnce("tok_1");
    fetchMock.mockResolvedValueOnce(Response.json({ detail: "down" }, { status: 503 }));
    const res = await invoke("zoho", `?workspace_id=${WORKSPACE_UUID}`);
    expect(res.status).toBe(302);
    const location = res.headers.get("location");
    expect(location).toBeTruthy();
    const loc = new URL(location ?? "");
    expect(loc.pathname).toBe("/connectors/complete");
    expect(loc.searchParams.get("reason")).toBe("unavailable");
    expect(cookieSetMock).not.toHaveBeenCalled();
  });
});
