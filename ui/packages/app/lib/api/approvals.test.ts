import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  approveApproval,
  denyApproval,
  getApprovalStatus,
  listApprovals,
  type ApprovalGate,
} from "./approvals";

// Constants — RULE UFS. URL fragments + tokens reused across multiple tests.
const WORKSPACE_ID = "ws_test_001";
const TOKEN = "token_abc";
const GATE_ID = "01999999-0000-7000-8000-000000000001";
const FLEET_ID = "0195b4ba-8d3a-7f13-8abc-2b3e1e0aa701";
const PATH_PREFIX = `/v1/workspaces/${WORKSPACE_ID}/approvals`;
const BACKEND_BASE = "/backend";

const fetchMock = vi.fn();

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  fetchMock.mockReset();
  vi.unstubAllGlobals();
});

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function gateFixture(over: Partial<ApprovalGate> = {}): ApprovalGate {
  return {
    gate_id: GATE_ID,
    fleet_id: FLEET_ID,
    fleet_name: "approvals-a",
    workspace_id: WORKSPACE_ID,
    action_id: "act_001",
    tool_name: "write_repo",
    action_name: "create_pr",
    gate_type: "destructive_action",
    proposed_action: "Open PR titled wire approval inbox",
    evidence: { files: ["a", "b"], loc: 42 },
    blast_radius: "single repo branch",
    status: "pending",
    detail: "",
    created_at: "2023-11-14T22:13:20Z",
    expires_at: "2023-11-15T22:13:20Z",
    resolved_at: null,
    resolved_by: "",
    resolved_by_name: "",
    ...over,
  };
}

// ── listApprovals ──────────────────────────────────────────────────────

it("reads only the selected gate with the active credential and no cached response", async () => {
  const scope = {workspace_id: WORKSPACE_ID, fleet_id: FLEET_ID, gate_id: GATE_ID};
  fetchMock.mockResolvedValueOnce(jsonResponse(gateFixture()));
  await expect(getApprovalStatus(scope, TOKEN)).resolves.toEqual({kind: "open", status: "pending"});
  expect(fetchMock).toHaveBeenCalledWith(`${BACKEND_BASE}${PATH_PREFIX}/${GATE_ID}`,
    expect.objectContaining({method: "GET", cache: "no-store", headers: expect.objectContaining({Authorization: `Bearer ${TOKEN}`})}));
  fetchMock.mockResolvedValueOnce(jsonResponse(gateFixture({fleet_id: "other"})));
  await expect(getApprovalStatus(scope, TOKEN)).rejects.toMatchObject({status: 502});
});

it.each([
  ["status", () => getApprovalStatus({workspace_id: WORKSPACE_ID, fleet_id: FLEET_ID, gate_id: GATE_ID}, TOKEN)],
  ["list", () => listApprovals(WORKSPACE_ID, TOKEN, {fleetId: FLEET_ID, status: "pending", limit: 1})],
] as const)("aborts an unanswered approvals %s at its ten-second deadline", async (_, readApproval) => {
  const controller = new AbortController();
  const deadline = vi.spyOn(AbortSignal, "timeout").mockReturnValueOnce(controller.signal);
  try {
    fetchMock.mockImplementationOnce((_url: string, init: RequestInit) => new Promise<Response>((_, reject) => {
      expect(init.signal).toBe(controller.signal);
      controller.signal.addEventListener("abort", () => reject(controller.signal.reason), {once: true});
    }));
    const read = readApproval();
    expect(deadline).toHaveBeenCalledExactlyOnceWith(10_000);
    const timedOut = expect(read).rejects.toMatchObject({status: 408, code: "TIMEOUT"});
    controller.abort(new DOMException("Deadline reached", "TimeoutError"));
    await timedOut;
  } finally {
    deadline.mockRestore();
  }
});

describe("listApprovals", () => {
  it("calls /v1/workspaces/{ws}/approvals with no querystring by default", async () => {
    fetchMock.mockResolvedValueOnce(
      jsonResponse({ items: [gateFixture()], next_cursor: null }),
    );
    const result = await listApprovals(WORKSPACE_ID, TOKEN);
    expect(fetchMock).toHaveBeenCalledWith(
      `${BACKEND_BASE}${PATH_PREFIX}`,
      expect.objectContaining({
        method: "GET",
        cache: "no-store",
        headers: expect.objectContaining({ Authorization: `Bearer ${TOKEN}` }),
      }),
    );
    expect(result.items).toHaveLength(1);
    expect(result.next_cursor).toBeNull();
  });

  it("threads fleetId, gateType, status, cursor, limit into the query string", async () => {
    fetchMock.mockResolvedValueOnce(jsonResponse({ items: [], next_cursor: null }));
    await listApprovals(WORKSPACE_ID, TOKEN, {
      status: "pending",
      fleetId: FLEET_ID,
      gateType: "cost_overrun",
      cursor: "cur_abc",
      limit: 25,
    });
    const url = fetchMock.mock.calls[0]![0] as string;
    expect(url).toContain(`fleet_id=${encodeURIComponent(FLEET_ID)}`);
    expect(url).toContain("gate_type=cost_overrun");
    expect(url).toContain("status=pending");
    expect(url).toContain("cursor=cur_abc");
    expect(url).toContain("limit=25");
  });

  it("throws ApiError on non-2xx (404 unknown gate / cross-workspace)", async () => {
    fetchMock.mockResolvedValueOnce(jsonResponse({ error: "not_found" }, 404));
    await expect(listApprovals(WORKSPACE_ID, TOKEN)).rejects.toBeTruthy();
  });
});




// On the server (no `window`) the resolve fetch targets the absolute API
// base instead of the `/backend` proxy. afterEach's unstubAllGlobals
// restores `window`; the env var is restored explicitly.
describe("resolve base URL — server-side (window undefined)", () => {
  function resolved() {
    return jsonResponse({
      gate_id: GATE_ID,
      action_id: "a",
      outcome: "approved",
      resolved_at: "1970-01-01T00:00:00.001Z",
      resolved_by: "user:x",
    });
  }

  it("uses NEXT_PUBLIC_API_URL when set", async () => {
    vi.stubGlobal("window", undefined);
    const prev = process.env.NEXT_PUBLIC_API_URL;
    process.env.NEXT_PUBLIC_API_URL = "https://api-test.agentsfleet.net";
    try {
      fetchMock.mockResolvedValueOnce(resolved());
      await approveApproval(WORKSPACE_ID, GATE_ID, TOKEN);
      const [url] = fetchMock.mock.calls[0] as [string, RequestInit];
      expect(url).toBe(`https://api-test.agentsfleet.net${PATH_PREFIX}/${GATE_ID}/approve`);
    } finally {
      if (prev === undefined) delete process.env.NEXT_PUBLIC_API_URL;
      else process.env.NEXT_PUBLIC_API_URL = prev;
    }
  });

  it("throws when NEXT_PUBLIC_API_URL is unset instead of guessing a backend", async () => {
    vi.stubGlobal("window", undefined);
    const prev = process.env.NEXT_PUBLIC_API_URL;
    delete process.env.NEXT_PUBLIC_API_URL;
    try {
      await expect(denyApproval(WORKSPACE_ID, GATE_ID, TOKEN)).rejects.toThrow(
        /NEXT_PUBLIC_API_URL is unset/,
      );
      expect(fetchMock).not.toHaveBeenCalled();
    } finally {
      if (prev !== undefined) process.env.NEXT_PUBLIC_API_URL = prev;
    }
  });
});
