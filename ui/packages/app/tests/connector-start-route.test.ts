import { beforeEach, describe, expect, it, vi } from "vitest";

const { credential, startConnect, cookieSet } = vi.hoisted(() => ({
  credential: vi.fn(),
  startConnect: vi.fn(),
  cookieSet: vi.fn(),
}));

vi.mock("@/lib/auth/credential", () => ({ credential }));
vi.mock("@/lib/api/connectors", () => ({ startConnect }));
vi.mock("next/headers", () => ({
  cookies: async () => ({ set: cookieSet }),
}));

import { GET } from "@/app/api/connectors/[provider]/start/route";
import { CONNECTOR_RETURN_COOKIE } from "@/lib/connectors/completion";

const WS = "0190d5c2-7e1a-7000-8000-000000000001";

beforeEach(() => {
  vi.resetAllMocks();
});

describe("GET /api/connectors/[provider]/start", () => {
  it("rejects invalid provider slugs with 400", async () => {
    const res = await GET(new Request(`https://app.test/api/connectors/bad/start?workspace_id=${WS}`), {
      params: Promise.resolve({ provider: "../evil" }),
    });
    expect(res.status).toBe(400);
    expect(startConnect).not.toHaveBeenCalled();
  });

  it("rejects missing or invalid workspace_id with 400", async () => {
    const res = await GET(new Request("https://app.test/api/connectors/github/start"), {
      params: Promise.resolve({ provider: "github" }),
    });
    expect(res.status).toBe(400);
    const traversal = await GET(
      new Request("https://app.test/api/connectors/github/start?workspace_id=ws?bad=1"),
      { params: Promise.resolve({ provider: "github" }) },
    );
    expect(traversal.status).toBe(400);
  });

  it("redirects to the recovery page when unauthenticated", async () => {
    credential.mockResolvedValueOnce(null);
    const res = await GET(new Request(`https://app.test/api/connectors/notion-mcp/start?workspace_id=${WS}`), {
      params: Promise.resolve({ provider: "notion-mcp" }),
    });
    expect(res.status).toBe(302);
    expect(res.headers.get("location")).toBe(
      `https://app.test/connectors/complete?reason=session&return_to=%2Fw%2F${WS}%2Fintegrations`,
    );
  });

  it("sets the return cookie and returns a direct 302 redirect to the vendor install URL", async () => {
    credential.mockResolvedValueOnce("tok_123");
    startConnect.mockResolvedValueOnce({ install_url: "https://mcp.notion.com/authorize?state=abc" });
    const res = await GET(new Request(`https://app.test/api/connectors/notion-mcp/start?workspace_id=${WS}`), {
      params: Promise.resolve({ provider: "notion-mcp" }),
    });
    expect(startConnect).toHaveBeenCalledWith("notion-mcp", WS, "tok_123");
    expect(cookieSet).toHaveBeenCalledWith(
      `${CONNECTOR_RETURN_COOKIE}notion-mcp`,
      `/w/${WS}/integrations`,
      expect.objectContaining({ httpOnly: true, sameSite: "lax", path: "/" }),
    );
    expect(res.status).toBe(302);
    expect(res.headers.get("location")).toBe("https://mcp.notion.com/authorize?state=abc");
  });

  it("redirects to the recovery page when startConnect fails", async () => {
    credential.mockResolvedValueOnce("tok_123");
    startConnect.mockRejectedValueOnce(new Error("backend down"));
    const res = await GET(new Request(`https://app.test/api/connectors/jira/start?workspace_id=${WS}`), {
      params: Promise.resolve({ provider: "jira" }),
    });
    expect(res.status).toBe(302);
    expect(res.headers.get("location")).toBe(
      `https://app.test/connectors/complete?reason=unavailable&return_to=%2Fw%2F${WS}%2Fintegrations`,
    );
  });
});
