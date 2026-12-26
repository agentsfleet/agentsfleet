import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  directRawFetch,
  directVoidOrAction,
  isAllowedDirectOrigin,
  isDirectBrowserApiEligible,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
} from "./browser-api";
import { probeMcpDirectOrAction } from "@/app/(dashboard)/settings/apps/components/McpServerRow";
import { disconnectApp } from "@/app/(dashboard)/settings/apps/components/app-rows";
import {
  checkApprovalDirectOrAction,
  resolveApprovalDirectOrAction,
} from "./browser-approval-api";
import { APPROVAL_DECISION } from "@/lib/api/approvals-types";

const fetchMock = vi.fn<(input: RequestInfo | URL, init?: RequestInit) => Promise<Response>>();

const IDENTITY = {
  workspace_id: "ws_1",
  fleet_id: "fleet_1",
  gate_id: "gate_1",
  action_id: "act_1",
};

const RESOLVED_BODY = {
  gate_id: "gate_1",
  action_id: "act_1",
  outcome: "approved",
  resolved_at: "2026-12-15T10:00:00Z",
  resolved_by: "user_1",
};

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
  reloadBrowserApiConfig();
});

afterEach(() => {
  registerBrowserTokenSource(null);
  fetchMock.mockReset();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  reloadBrowserApiConfig();
});

describe("browser-api", () => {
  it("leaves the multipart boundary to fetch", async () => {
    registerBrowserTokenSource(async () => "browser-session");
    const body = new FormData();
    fetchMock.mockResolvedValueOnce(new Response());
    await directRawFetch("/v1/files", {method: "POST", body});
    const init = fetchMock.mock.calls[0]?.[1];
    expect(init?.body).toBe(body);
    expect(new Headers(init?.headers).has("Content-Type")).toBe(false);
  });
  it("falls back when no token source is registered, returns null, or throws", async () => {
    const fallback = vi.fn().mockResolvedValue({ ok: true as const, data: "fb" });
    expect(await directVoidOrAction("/v1/x", { method: "DELETE" }, fallback)).toEqual({ ok: true, data: undefined });
    const failFallback = vi.fn().mockResolvedValue({ ok: false as const, error: "fb err" });
    expect(await directVoidOrAction("/v1/x", { method: "DELETE" }, failFallback)).toEqual({ ok: false, error: "fb err" });
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({ ok: true, data: "fb" });
    expect(await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).toEqual({
      ok: true,
      data: "fb",
    });
    expect(await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).toEqual({ ok: true, data: "fb" });

    registerBrowserTokenSource(async () => null);
    expect(await directVoidOrAction("/v1/x", { method: "DELETE" }, fallback)).toEqual({ ok: true, data: undefined });
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({ ok: true, data: "fb" });

    registerBrowserTokenSource(async () => { throw new Error("clerk offline"); });
    expect(await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).toEqual({
      ok: true,
      data: "fb",
    });
    expect(await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).toEqual({ ok: true, data: "fb" });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("gates direct CORS strictly to canonical origins and falls back on localhost/preview or unset API URL", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn().mockResolvedValue({ ok: true as const, data: "fb" });

    expect(isAllowedDirectOrigin("https://app-dev.agentsfleet.net", "https://api-dev.agentsfleet.net")).toBe(true);
    expect(isAllowedDirectOrigin("https://app.agentsfleet.net", "https://api.agentsfleet.net")).toBe(true);
    expect(
      isAllowedDirectOrigin("https://app.agentsfleet.net", "https://api.agentsfleet.net", "https://app.agentsfleet.net:443/w/1"),
    ).toBe(true);
    expect(
      isAllowedDirectOrigin("https://app.agentsfleet.net", "https://api.agentsfleet.net", "not-a-url"),
    ).toBe(true);
    expect(isAllowedDirectOrigin("https://preview.vercel.app", "https://api-dev.agentsfleet.net")).toBe(false);
    expect(isAllowedDirectOrigin("http://app-dev.agentsfleet.net", "https://api-dev.agentsfleet.net")).toBe(false);
    expect(isAllowedDirectOrigin("http://localhost:3000", "https://api-dev.agentsfleet.net")).toBe(false);

    vi.stubEnv("NEXT_PUBLIC_APP_URL", "");
    reloadBrowserApiConfig();
    expect(await directVoidOrAction("/v1/x", { method: "DELETE" }, fallback)).toEqual({ ok: true, data: undefined });
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();

    vi.stubEnv("NEXT_PUBLIC_API_URL", "");
    reloadBrowserApiConfig();
    expect(isDirectBrowserApiEligible()).toBe(false);
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();

    vi.stubEnv("NEXT_PUBLIC_API_URL", "not-a-valid-url");
    reloadBrowserApiConfig();
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();

    vi.stubEnv("NEXT_PUBLIC_API_URL", window.location.origin);
    reloadBrowserApiConfig();
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    expect(await directRawFetch("/v1/same", { method: "GET" })).not.toBeNull();

    const savedWindow = globalThis.window;
    Object.defineProperty(globalThis, "window", { value: undefined, configurable: true });
    try {
      expect(isDirectBrowserApiEligible()).toBe(false);
      expect(await directRawFetch("/v1/ssr", { method: "GET" })).toBeNull();
    } finally {
      Object.defineProperty(globalThis, "window", { value: savedWindow, configurable: true });
    }
  });

  it("handles 200, 204, and body-cancel rejections without credentials", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    const okWithRejectingCancel = new Response(JSON.stringify({ id: "1" }), { status: 200 });
    if (okWithRejectingCancel.body) {
      vi.spyOn(okWithRejectingCancel.body, "cancel").mockRejectedValueOnce(new Error("stream cancel"));
    }
    fetchMock.mockResolvedValueOnce(okWithRejectingCancel);
    expect(await directVoidOrAction("/v1/test", { method: "PATCH" }, fallback)).toEqual({ ok: true, data: undefined });
    const firstInit = fetchMock.mock.calls[0]?.[1];
    expect(firstInit?.credentials).toBeUndefined();
    // No clock of ours: the daemon, the connection or the closing page ends it.
    expect(firstInit?.signal).toBeUndefined();

    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 }));
    expect(await directVoidOrAction("/v1/test", { method: "DELETE" }, fallback)).toEqual({ ok: true, data: undefined });
  });

  it("maps problem+json, statusText, HTTP status, and transport errors cleanly", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ user_message: "Curated", error_code: "UZ-TEST-001" }), { status: 409 }),
    );
    expect(await directVoidOrAction("/v1/test", { method: "DELETE" }, fallback)).toEqual({
      ok: false, error: "Curated", status: 409, errorCode: "UZ-TEST-001",
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "Detail msg" }), { status: 400 }));
    expect(await directVoidOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false, error: "Detail msg", status: 400, errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ title: "Title msg" }), { status: 403 }));
    expect(await directVoidOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false, error: "Title msg", status: 403, errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response("null", { status: 502, statusText: "Bad Gateway" }));
    expect(await directVoidOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false, error: "Bad Gateway", status: 502, errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response("not-json", { status: 500, statusText: "" }));
    expect(await directVoidOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false, error: "HTTP 500", status: 500, errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockRejectedValueOnce(new Error("socket closed"));
    expect((await directVoidOrAction("/v1/test", { method: "POST" }, fallback)).ok).toBe(false);
    expect(fallback).not.toHaveBeenCalled();
  });

  it("checks approval status directly (valid, invalid payload, non-2xx, transport error)", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ ...IDENTITY, status: "pending", resolved_at: null, resolved_by: "" }), { status: 200 }),
    );
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({
      ok: true, data: { kind: "open" },
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ gate_id: "wrong" }), { status: 200 }));
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toMatchObject({ ok: false, status: 502 });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "missing" }), { status: 404 }));
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toMatchObject({ ok: false, status: 404 });

    fetchMock.mockRejectedValueOnce(new Error("offline"));
    expect((await checkApprovalDirectOrAction(IDENTITY, fallback)).ok).toBe(false);
  });

  it("resolves approvals directly across 200, 409 already_resolved, and malformed 200", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify(RESOLVED_BODY), { status: 200 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toEqual({ ok: true, data: { kind: "resolved", data: RESOLVED_BODY } });

    const already = { ...RESOLVED_BODY, error_code: "UZ-APPROVAL-006", detail: "Already decided" };
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify(already), { status: 409 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.DENY, {}, fallback),
    ).toEqual({ ok: true, data: { kind: "already_resolved", data: already } });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ bad: true }), { status: 200 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toMatchObject({ ok: false, status: 502 });
  });

  it("resolves approvals directly across 409/403/503 refusals, mid-body abort, and transport error", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ user_message: "Archived", error_code: "UZ-AGT-020" }), { status: 409 }),
    );
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toEqual({ ok: false, error: "Archived", status: 409, errorCode: "UZ-AGT-020" });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "Denied" }), { status: 403 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toEqual({ ok: false, error: "Denied", status: 403, errorCode: "UZ-UNKNOWN" });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ title: "Forbidden" }), { status: 403 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toEqual({ ok: false, error: "Forbidden", status: 403, errorCode: "UZ-UNKNOWN" });

    fetchMock.mockResolvedValueOnce(new Response("not-json", { status: 503 }));
    expect(
      await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback),
    ).toEqual({ ok: false, error: "Resolve failed: HTTP 503", status: 503, errorCode: "UZ-UNKNOWN" });

    const aborted409 = new Response(null, { status: 409 });
    vi.spyOn(aborted409, "json").mockRejectedValueOnce(new DOMException("timed out", "TimeoutError"));
    fetchMock.mockResolvedValueOnce(aborted409);
    const uncertain = await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback);
    expect(uncertain.ok).toBe(false);
    expect(uncertain).not.toHaveProperty("status");

    fetchMock.mockRejectedValueOnce(new Error("timeout"));
    expect((await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).ok).toBe(false);
  });

  it("probes MCP servers directly and safely narrows non-object payloads", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    expect(await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).toEqual({ ok: true, data: { connected: true } });

    fetchMock.mockResolvedValueOnce(new Response("null", { status: 200 }));
    expect(await probeMcpDirectOrAction("srv_1", fallback)).toEqual({ ok: true, data: { connected: false } });

    fetchMock.mockResolvedValueOnce(new Response("not-json", { status: 200 }));
    expect(await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).toEqual({ ok: true, data: { connected: false } });

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ detail: "unreachable", error_code: "UZ-MCP-005" }), { status: 502 }),
    );
    expect(await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).toEqual({
      ok: false, error: "unreachable", status: 502, errorCode: "UZ-MCP-005",
    });

    fetchMock.mockRejectedValueOnce(new Error("offline"));
    expect((await probeMcpDirectOrAction("srv_1", fallback, "0199a801-1000-7000-8000-000000000001")).ok).toBe(false);
  });
});

it.each(["", " ", "ws_1", "550e8400-e29b-41d4-a716-446655440000"])("refuses %j before direct browser or fallback requests", async workspace => {
  const fallback = vi.fn();
  registerBrowserTokenSource(async () => "browser-session");
  expect(await disconnectApp("github", workspace)).toMatchObject({ok: false, status: 400});
  expect(await probeMcpDirectOrAction("server", fallback, workspace)).toMatchObject({ok: false, status: 400});
  expect(fetchMock).not.toHaveBeenCalled();
  expect(fallback).not.toHaveBeenCalled();
});
