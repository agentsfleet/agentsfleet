import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  directJsonOrAction,
  directRawFetch,
  probeMcpDirectOrAction,
  registerBrowserTokenSource,
} from "./browser-api";
import {
  checkApprovalDirectOrAction,
  resolveApprovalDirectOrAction,
} from "./browser-approval-api";
import { APPROVAL_DECISION } from "@/lib/api/approvals-types";

const fetchMock = vi.fn();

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
});

afterEach(() => {
  registerBrowserTokenSource(null);
  fetchMock.mockReset();
  vi.unstubAllGlobals();
});

describe("browser-api", () => {
  it("falls back when no token source is registered, returns null, or throws", async () => {
    const fallback = vi.fn().mockResolvedValue({ ok: true as const, data: "fb" });
    expect(await directJsonOrAction("/v1/x", { method: "GET" }, fallback)).toEqual({ ok: true, data: "fb" });
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({ ok: true, data: "fb" });
    expect(await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).toEqual({
      ok: true,
      data: "fb",
    });
    expect(await probeMcpDirectOrAction("ws_1", "srv_1", fallback)).toEqual({ ok: true, data: "fb" });

    registerBrowserTokenSource(async () => null);
    expect(await directJsonOrAction("/v1/x", { method: "GET" }, fallback)).toEqual({ ok: true, data: "fb" });
    expect(await directRawFetch("/v1/x", { method: "GET" })).toBeNull();
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({ ok: true, data: "fb" });

    registerBrowserTokenSource(async () => {
      throw new Error("clerk offline");
    });
    expect(await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).toEqual({
      ok: true,
      data: "fb",
    });
    expect(await probeMcpDirectOrAction("ws_1", "srv_1", fallback)).toEqual({ ok: true, data: "fb" });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("handles 200, 204, problem+json, statusText fallback, HTTP fallback, and transport errors in directJsonOrAction", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ id: "1" }), { status: 200 }));
    expect(await directJsonOrAction("/v1/test", { method: "GET" }, fallback)).toEqual({ ok: true, data: { id: "1" } });

    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 }));
    expect(await directJsonOrAction("/v1/test", { method: "DELETE" }, fallback)).toEqual({ ok: true, data: undefined });

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ user_message: "Curated", error_code: "UZ-TEST-001" }), { status: 409 }),
    );
    expect(await directJsonOrAction("/v1/test", { method: "DELETE" }, fallback)).toEqual({
      ok: false,
      error: "Curated",
      status: 409,
      errorCode: "UZ-TEST-001",
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "Detail msg" }), { status: 400 }));
    expect(await directJsonOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false,
      error: "Detail msg",
      status: 400,
      errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ title: "Title msg" }), { status: 403 }));
    expect(await directJsonOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false,
      error: "Title msg",
      status: 403,
      errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response("not-json", { status: 502, statusText: "Bad Gateway" }));
    expect(await directJsonOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false,
      error: "Bad Gateway",
      status: 502,
      errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockResolvedValueOnce(new Response("not-json", { status: 500, statusText: "" }));
    expect(await directJsonOrAction("/v1/test", { method: "POST" }, fallback)).toEqual({
      ok: false,
      error: "HTTP 500",
      status: 500,
      errorCode: "UZ-UNKNOWN",
    });

    fetchMock.mockRejectedValueOnce(new Error("socket closed"));
    const failed = await directJsonOrAction("/v1/test", { method: "POST" }, fallback);
    expect(failed.ok).toBe(false);
    expect(fallback).not.toHaveBeenCalled();
  });

  it("checks approval status directly (valid, invalid payload, non-2xx, transport error)", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ ...IDENTITY, status: "pending", resolved_at: null, resolved_by: "" }), { status: 200 }),
    );
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toEqual({
      ok: true,
      data: { kind: "open", status: "pending" },
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ gate_id: "wrong" }), { status: 200 }));
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toMatchObject({ ok: false, status: 502 });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "missing" }), { status: 404 }));
    expect(await checkApprovalDirectOrAction(IDENTITY, fallback)).toMatchObject({ ok: false, status: 404 });

    fetchMock.mockRejectedValueOnce(new Error("offline"));
    expect((await checkApprovalDirectOrAction(IDENTITY, fallback)).ok).toBe(false);
  });

  it("resolves approvals directly across 200, 409 already_resolved, 200 malformed, 409 refusal, error fallbacks, and transport error", async () => {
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

    fetchMock.mockRejectedValueOnce(new Error("timeout"));
    expect(
      (await resolveApprovalDirectOrAction("ws_1", "gate_1", APPROVAL_DECISION.APPROVE, {}, fallback)).ok,
    ).toBe(false);
  });

  it("probes MCP servers directly and maps { ok } to { connected }", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const fallback = vi.fn();

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    expect(await probeMcpDirectOrAction("ws_1", "srv_1", fallback)).toEqual({
      ok: true,
      data: { connected: true },
    });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "unreachable", error_code: "UZ-MCP-005" }), { status: 502 }));
    expect(await probeMcpDirectOrAction("ws_1", "srv_1", fallback)).toEqual({
      ok: false,
      error: "unreachable",
      status: 502,
      errorCode: "UZ-MCP-005",
    });

    fetchMock.mockRejectedValueOnce(new Error("offline"));
    expect((await probeMcpDirectOrAction("ws_1", "srv_1", fallback)).ok).toBe(false);
  });

  it("refuses to guess API origin when NEXT_PUBLIC_API_URL is unset", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    const prev = process.env.NEXT_PUBLIC_API_URL;
    delete process.env.NEXT_PUBLIC_API_URL;
    try {
      await expect(directRawFetch("/v1/x", { method: "GET" })).rejects.toThrow("NEXT_PUBLIC_API_URL is unset");
    } finally {
      process.env.NEXT_PUBLIC_API_URL = prev;
    }
  });
});
