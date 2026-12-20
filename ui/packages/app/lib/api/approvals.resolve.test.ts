import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, RequestCancelledError } from "./errors";
import {
  answerApproval,
  approveApproval,
  denyApproval,
  type AlreadyResolvedResponse,
  type ApprovalStatus,
  type ResolveResponse,
} from "./approvals";

// The resolve half of the approvals client (approve / deny / answer: the tagged
// union over 200 vs 409, error mapping, and body-read cancellation).

const WORKSPACE_ID = "ws_test_001";
const TOKEN = "token_abc";
const GATE_ID = "01999999-0000-7000-8000-000000000001";
const PATH_PREFIX = `/v1/workspaces/${WORKSPACE_ID}/approvals`;
const BACKEND_BASE = "/backend";
const ERR_ALREADY_RESOLVED = "UZ-APPROVAL-006" as const;
const ANSWER = "Yes — ship the 東京 build";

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

function resolveBody(
  outcome: ApprovalStatus,
  over: Partial<ResolveResponse> = {},
): ResolveResponse {
  return {
    gate_id: GATE_ID,
    action_id: "act_001",
    outcome,
    resolved_at: "2026-11-21T10:00:00Z",
    resolved_by: "user:user_abc",
    ...over,
  };
}

describe("approval resolution", () => {
  it.each([
    {
      label: "approve without reason",
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      segment: "approve",
      expectedBody: {},
      receipt: resolveBody("approved"),
    },
    {
      label: "approve with reason",
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN, "looks good"),
      segment: "approve",
      expectedBody: { reason: "looks good" },
      receipt: resolveBody("approved"),
    },
    {
      label: "deny with reason",
      call: () => denyApproval(WORKSPACE_ID, GATE_ID, TOKEN, "blocking"),
      segment: "deny",
      expectedBody: { reason: "blocking" },
      receipt: resolveBody("denied"),
    },
    {
      label: "answer question gate",
      call: () => answerApproval(WORKSPACE_ID, GATE_ID, TOKEN, ANSWER),
      segment: "answer",
      expectedBody: { answer: ANSWER },
      receipt: resolveBody("answered", { action_id: "ask_user", resolved_by: "user:x" }),
    },
  ])("200 resolved: $label", async ({ call, segment, expectedBody, receipt }) => {
    fetchMock.mockResolvedValueOnce(jsonResponse(receipt));
    const result = await call();
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`${BACKEND_BASE}${PATH_PREFIX}/${GATE_ID}/${segment}`);
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual(expectedBody);
    expect(result).toEqual({ kind: "resolved", data: receipt });
  });

  it.each([
    {
      label: "approve already resolved by slack",
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      body: {
        ...resolveBody("approved", { resolved_by: "slack:webhook" }),
        error_code: ERR_ALREADY_RESOLVED,
        detail: "already resolved by slack",
      } satisfies AlreadyResolvedResponse,
    },
    {
      label: "deny already resolved without reason",
      call: () => denyApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      body: {
        ...resolveBody("denied", { resolved_by: "slack:interaction" }),
        error_code: ERR_ALREADY_RESOLVED,
        detail: "x",
      } satisfies AlreadyResolvedResponse,
    },
    {
      label: "answer already decided first",
      call: () => answerApproval(WORKSPACE_ID, GATE_ID, TOKEN, "No"),
      body: {
        ...resolveBody("answered", { action_id: "ask_user", resolved_by: "user:x" }),
        error_code: ERR_ALREADY_RESOLVED,
        detail: "already answered",
      } satisfies AlreadyResolvedResponse,
    },
  ])("409 already_resolved: $label", async ({ call, body }) => {
    fetchMock.mockResolvedValueOnce(jsonResponse(body, 409));
    const result = await call();
    expect(result).toEqual({ kind: "already_resolved", data: body });
  });

  it.each([
    {
      label: "500 with detail body",
      setup: () => fetchMock.mockResolvedValueOnce(jsonResponse({ detail: "internal db error" }, 500)),
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      expected: { status: 500, code: "UZ-UNKNOWN", message: "internal db error" },
      expectApiError: true,
    },
    {
      label: "503 empty body falls back to generic HTTP status message",
      setup: () => fetchMock.mockResolvedValueOnce(jsonResponse({}, 503)),
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      expected: { status: 503, code: "UZ-UNKNOWN", message: "Resolve failed: HTTP 503" },
      expectApiError: true,
    },
    {
      label: "503 preserves real error_code on ApiError",
      setup: () => fetchMock.mockResolvedValueOnce(
        jsonResponse({ error_code: "UZ-APPROVAL-004", detail: "gate service unavailable" }, 503),
      ),
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      expected: { status: 503, code: "UZ-APPROVAL-004", message: "gate service unavailable" },
      expectApiError: true,
    },
    {
      label: "409 archived fleet refusal carries UZ-AGT-020",
      setup: () => fetchMock.mockResolvedValueOnce(
        jsonResponse({ error_code: "UZ-AGT-020", detail: "fleet is archived" }, 409),
      ),
      call: () => answerApproval(WORKSPACE_ID, GATE_ID, TOKEN, ANSWER),
      expected: { status: 409, code: "UZ-AGT-020", message: "fleet is archived" },
      expectApiError: true,
    },
    {
      label: "400 empty answer refusal carries UZ-REQ-001",
      setup: () => fetchMock.mockResolvedValueOnce(
        jsonResponse({ error_code: "UZ-REQ-001", detail: "answer is empty" }, 400),
      ),
      call: () => answerApproval(WORKSPACE_ID, GATE_ID, TOKEN, ""),
      expected: { status: 400, code: "UZ-REQ-001", message: "answer is empty" },
      expectApiError: true,
    },
    {
      label: "200 non-JSON body refuses to confirm decision",
      setup: () => fetchMock.mockResolvedValueOnce(new Response("<<not json", { status: 200 })),
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      expected: { status: 502, code: "UZ-UNKNOWN", message: expect.stringContaining("could not be confirmed") },
      expectApiError: true,
    },
    {
      label: "200 receipt with mismatched decision outcome is refused",
      setup: () => fetchMock.mockResolvedValueOnce(jsonResponse(resolveBody("denied", { action_id: "ask_user" }), 200)),
      call: () => answerApproval(WORKSPACE_ID, GATE_ID, TOKEN, ANSWER),
      expected: { status: 502, code: "UZ-UNKNOWN" },
      expectApiError: true,
    },
    {
      label: "fetch network rejection propagates",
      setup: () => fetchMock.mockRejectedValueOnce(new Error("ECONNRESET")),
      call: () => approveApproval(WORKSPACE_ID, GATE_ID, TOKEN),
      expected: { message: expect.stringMatching(/ECONNRESET/) },
      expectApiError: false,
    },
  ])("error path: $label", async ({ setup, call, expected, expectApiError }) => {
    setup();
    const pending = call();
    await expect(pending).rejects.toMatchObject(expected);
    if (expectApiError) {
      await expect(pending).rejects.toBeInstanceOf(ApiError);
    }
  });

  it("reports a body read cut by navigation as a cancelled request, not an empty success", async () => {
    const cut = new Response(null, { status: 200 });
    vi.spyOn(cut, "json").mockRejectedValueOnce(new DOMException("The user aborted a request.", "AbortError"));
    fetchMock.mockResolvedValueOnce(cut);
    await expect(approveApproval(WORKSPACE_ID, GATE_ID, TOKEN)).rejects.toBeInstanceOf(RequestCancelledError);
  });
});
