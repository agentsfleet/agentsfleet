import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HTTP_STATUS_UNAUTHORIZED } from "./errors";
import { DIRECT_FILES_UNAVAILABLE } from "./message-files";
import { postSteer } from "./fleet-steer";
import { registerBrowserTokenSource, reloadBrowserApiConfig } from "@/lib/auth/browser-api";
import { beginBrowserAuthHydration } from "@/lib/auth/browser-token-source";
import { ERROR_CODE } from "@/lib/errors";

const WORKSPACE = "ws/1";
const FLEET = "fleet 1";
const MESSAGE = "deploy the canary";
const OPERATION_ID = "0190a3b4-0000-7000-8000-000000000001";
// pin test: literal pins the route the browser POSTs to, ids encoded.
const ROUTE = "/live/v1/workspaces/ws%2F1/fleets/fleet%201/messages";
const ACCEPTED = { status: "accepted", turn_id: "1790573387481-566", replayed: false, disposition: "started" };
// What the parse hands back for a send that joined no run.
const PARSED = { ...ACCEPTED, folded_into_turn_id: null };
const HTTP_ACCEPTED = 202;
const HTTP_CONFLICT = 409;
const HTTP_BAD_GATEWAY = 502;

const fetchMock = vi.fn();

function answer(status: number, body: unknown, contentType = "application/json"): Response {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return new Response(text, { status, statusText: `status ${status}`, headers: { "Content-Type": contentType } });
}

function steer(signal = new AbortController().signal) {
  return postSteer(WORKSPACE, FLEET, MESSAGE, OPERATION_ID, signal);
}

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  registerBrowserTokenSource(null);
  fetchMock.mockReset();
  vi.unstubAllGlobals();
});

describe("postSteer", () => {
  it("should send text and files as one multipart request", async () => {
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
    registerBrowserTokenSource(async () => "browser-session");
    const files = [new File(["one"], "1.txt"), new File(["two"], "2.txt")];
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, ACCEPTED));
    const result = await postSteer(WORKSPACE, FLEET, MESSAGE, OPERATION_ID, new AbortController().signal, files);
    expect(result).toEqual({ok: true, data: PARSED});
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0] as [string, {body: FormData}];
    expect(new URL(url).pathname).toBe(ROUTE.slice(5));
    expect(JSON.parse(await (init.body.get("request") as Blob).text())).toEqual({message: MESSAGE, operation_id: OPERATION_ID});
    expect(init.body.getAll("file").map(file => (file as File).name)).toEqual(["1.txt", "2.txt"]);
    vi.unstubAllEnvs();
    reloadBrowserApiConfig();
  });

  it("should keep the files and send nothing when the direct path is off", async () => {
    const result = await postSteer(WORKSPACE, FLEET, "", OPERATION_ID, new AbortController().signal, [new File(["x"], "x")]);
    expect(result).toMatchObject({ok: false, error: DIRECT_FILES_UNAVAILABLE, status: 400});
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("sends a file of any size, and answers with the daemon's own sentence when it is too large", async () => {
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
    registerBrowserTokenSource(async () => "browser-session");
    const huge = new File([new Uint8Array(21 * 1024 * 1024)], "huge.pdf");
    fetchMock.mockResolvedValueOnce(answer(413, {title: "Payload too large", detail: "Uploaded file exceeds the 20 MiB limit", error_code: "UZ-REQ-002"}, "application/problem+json"));
    const result = await postSteer(WORKSPACE, FLEET, "", OPERATION_ID, new AbortController().signal, [huge]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(result).toEqual({ok: false, error: "Uploaded file exceeds the 20 MiB limit", status: 413, errorCode: "UZ-REQ-002"});
    vi.unstubAllEnvs();
    reloadBrowserApiConfig();
  });

  it("holds files until sign-in has loaded, past the pause a text send takes", async () => {
    vi.useFakeTimers();
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
    beginBrowserAuthHydration();
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, ACCEPTED));
    try {
      const sent = postSteer(WORKSPACE, FLEET, "", OPERATION_ID, new AbortController().signal, [new File(["x"], "x")]);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(fetchMock).not.toHaveBeenCalled();
      registerBrowserTokenSource(async () => "browser-session");
      expect(await sent).toEqual({ok: true, data: PARSED});
      expect(fetchMock.mock.calls[0]?.[1]?.body).toBeInstanceOf(FormData);
    } finally {
      vi.useRealTimers();
      vi.unstubAllEnvs();
      reloadBrowserApiConfig();
    }
  });

  it("reads an aborted direct file send as unconfirmed instead of direct-access unavailable", async () => {
    const controller = new AbortController();
    controller.abort();
    const result = await postSteer(WORKSPACE, FLEET, "", OPERATION_ID, controller.signal, [new File(["x"], "x")]);
    expect(result.ok).toBe(false);
    expect(result).not.toHaveProperty("status");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("POSTs one JSON steer to the same-origin route under the caller's signal, and reads the 202", async () => {
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, ACCEPTED));
    const signal = new AbortController().signal;
    expect(await steer(signal)).toEqual({ ok: true, data: PARSED });
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(ROUTE);
    expect(init.method).toBe("POST");
    expect(init.headers).toEqual({ "Content-Type": "application/json" });
    expect(typeof init.body).toBe("string");
    expect(JSON.parse(init.body as string)).toEqual({ message: MESSAGE, operation_id: OPERATION_ID });
    expect(init.signal).toBe(signal);
    expect(init.redirect).toBe("manual");
    expect(init.cache).toBe("no-store");
  });

  it("carries a refusal's status and code", async () => {
    fetchMock.mockResolvedValueOnce(
      answer(HTTP_CONFLICT, { detail: "conflict", error_code: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT }, "application/problem+json"),
    );
    expect(await steer()).toEqual({
      ok: false, error: "conflict", status: HTTP_CONFLICT, errorCode: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT,
    });
  });

  it("keeps a refusal's status when its body is not the problem shape", async () => {
    fetchMock.mockResolvedValueOnce(answer(HTTP_BAD_GATEWAY, "<html>bad gateway</html>", "text/html"));
    expect(await steer()).toEqual({ ok: false, error: `status ${HTTP_BAD_GATEWAY}`, status: HTTP_BAD_GATEWAY, errorCode: undefined });
    fetchMock.mockResolvedValueOnce(answer(HTTP_CONFLICT, { detail: 7 }));
    expect(await steer()).toEqual({ ok: false, error: `status ${HTTP_CONFLICT}`, status: HTTP_CONFLICT, errorCode: undefined });
  });


  it("reads a success without a receipt as no answer: the daemon may hold the message", async () => {
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, { status: "accepted" }));
    const result = await steer();
    expect(result.ok).toBe(false);
    expect(result).not.toHaveProperty("status");
  });

  it("reads where a folded send went, and the run it joined", async () => {
    const folded = { ...ACCEPTED, disposition: "folded", folded_into_turn_id: "0190d5c2-7e1a-7000-8000-00000000e00f" };
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, folded));
    expect(await steer()).toEqual({ ok: true, data: folded });
  });

  // The dashboard can deploy before the daemon, and `next dev` runs against
  // whichever daemon the dev API serves: a 202 that predates `disposition`
  // still proves the daemon holds the message, and it started its own run.
  it("reads a 202 without a disposition as a send that started", async () => {
    const { disposition: _absent, ...older } = ACCEPTED;
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, older));
    expect(await steer()).toEqual({ ok: true, data: PARSED });
  });

  it("reads a folded send's absent or null run as no run", async () => {
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, { ...ACCEPTED, disposition: "folded" }));
    expect(await steer()).toEqual({ ok: true, data: { ...PARSED, disposition: "folded" } });
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, { ...ACCEPTED, folded_into_turn_id: null }));
    expect(await steer()).toEqual({ ok: true, data: PARSED });
  });

  it("reads a disposition this app does not know as no answer", async () => {
    fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, { ...ACCEPTED, disposition: "later" }));
    expect((await steer()).ok).toBe(false);
  });

  it("reads the session check's redirect to sign-in as a 401", async () => {
    const redirected = answer(HTTP_ACCEPTED, "");
    Object.defineProperty(redirected, "type", { value: "opaqueredirect" });
    fetchMock.mockResolvedValueOnce(redirected);
    expect(await steer()).toMatchObject({ ok: false, status: HTTP_STATUS_UNAUTHORIZED, errorCode: ERROR_CODE.AUTH_401 });
  });

  it("answers an abort or a dead socket with no status, never a throw", async () => {
    fetchMock.mockRejectedValueOnce(new DOMException("aborted", "AbortError"));
    const result = await steer();
    expect(result.ok).toBe(false);
    expect(result).not.toHaveProperty("status");
  });

  it("POSTs directly to the API origin when a browser token source is active on a canonical origin", async () => {
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
    try {
      registerBrowserTokenSource(async () => "clerk-browser-jwt");
      fetchMock.mockResolvedValueOnce(answer(HTTP_ACCEPTED, ACCEPTED));
      expect(await steer()).toEqual({ ok: true, data: PARSED });
      const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
      expect(url).toBe(`${process.env.NEXT_PUBLIC_API_URL}/v1/workspaces/ws%2F1/fleets/fleet%201/messages`);
      expect(init.credentials).toBeUndefined();
      expect(new Headers(init.headers).get("authorization")).toBe("Bearer clerk-browser-jwt");

      // Preserves curated user_message and title on direct refusals.
      fetchMock.mockResolvedValueOnce(answer(409, { user_message: "Curated refusal", detail: "raw", error_code: "UZ-TEST-1" }));
      expect(await steer()).toEqual({ ok: false, error: "Curated refusal", status: 409, errorCode: "UZ-TEST-1" });
      fetchMock.mockResolvedValueOnce(answer(403, { title: "Forbidden title" }));
      expect(await steer()).toEqual({ ok: false, error: "Forbidden title", status: 403, errorCode: undefined });
    } finally {
      vi.unstubAllEnvs();
      reloadBrowserApiConfig();
    }
  });

  it("matches both same-origin proxy and direct steer pathnames", async () => {
    const { isSteerMessagesPathname } = await import("./fleets-types");
    expect(isSteerMessagesPathname("/live/v1/workspaces/ws_1/fleets/fl_1/messages", "ws_1", "fl_1")).toBe(true);
    expect(isSteerMessagesPathname("/v1/workspaces/ws_1/fleets/fl_1/messages", "ws_1", "fl_1")).toBe(true);
    expect(isSteerMessagesPathname("/v1/workspaces/ws_1/fleets/fl_2/messages", "ws_1", "fl_1")).toBe(false);
  });
});
