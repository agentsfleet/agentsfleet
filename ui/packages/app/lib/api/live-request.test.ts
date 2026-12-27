// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { z } from "zod";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import { definiteRefusal, liveRequest, losesAccess, RequestFailed, requestErrorMessage } from "./live-request";
import { response } from "@/tests/helpers/fleet-fixtures";

const Shape = z.object({value: z.string()});
const signal = (): AbortSignal => new AbortController().signal;
afterEach(() => vi.unstubAllGlobals());

describe("a browser request through the live proxy", () => {
  it("uses same-origin cookies, never a bearer, and sends a body and a version header as given", async () => {
    const fetch = vi.fn(async (_path: string, _init: RequestInit) => response({value: "ok"})); vi.stubGlobal("fetch", fetch);
    await expect(liveRequest({path: "/live/test", method: "POST", body: {text: "private"}, headers: {"If-Match": '"one"'}}, Shape, signal())).resolves.toEqual({value: "ok"});
    expect(fetch).toHaveBeenCalledWith("/live/test", expect.objectContaining({credentials: "same-origin", cache: "no-store", redirect: "error", body: '{"text":"private"}',
      headers: expect.objectContaining({"If-Match": '"one"', "Content-Type": "application/json"})}));
    expect(fetch.mock.calls[0]?.[1].headers).not.toHaveProperty("Authorization");
    await liveRequest({path: "/live/read"}, Shape, signal());
    const read = fetch.mock.calls[1]?.[1];
    expect(read).toMatchObject({method: "GET"});
    expect(read).not.toHaveProperty("body");
    expect(read?.headers).not.toHaveProperty("Content-Type");
  });
  it("shows a curated refusal with its code and version, never a raw problem detail", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(response({detail: "private-internal-trace", user_message: "Choose a model first.", error_code: "UZ-FLEET-005"}, 409, {ETag: '"two"'}))
      .mockResolvedValueOnce(response({detail: "private-internal-trace"}, 409)));
    await expect(liveRequest({path: "/live/test"}, Shape, signal())).rejects.toMatchObject({message: "Choose a model first.", status: 409, code: "UZ-FLEET-005", etag: '"two"'});
    const second = await liveRequest({path: "/live/test"}, Shape, signal()).catch((cause: unknown) => cause);
    expect(requestErrorMessage(second)).toContain("Refresh the page");
    expect(requestErrorMessage(second)).not.toContain("private-internal-trace");
  });
  it.each([401, 403, 404, 410])("keeps the access refusal %i even for a body that is not JSON", async (status) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("not-json", {status})));
    const failure = await liveRequest({path: "/live/test"}, Shape, signal()).catch((cause: unknown) => cause);
    expect(failure).toMatchObject({status, code: undefined});
    expect(losesAccess(failure)).toBe(true);
    expect(definiteRefusal(failure)).toBe(true);
  });
  it("names each access refusal in its own words", () => {
    expect(requestErrorMessage(new RequestFailed("x", 401))).toContain("sign-in session has expired");
    expect(requestErrorMessage(new RequestFailed("x", 403))).toContain("doesn’t have access");
    expect(requestErrorMessage(new RequestFailed("x", 404))).toContain("no longer available");
    expect(requestErrorMessage(new RequestFailed("x", 410))).toContain("no longer available");
    expect(requestErrorMessage(new RequestFailed("The name is taken.", 409))).toBe("The name is taken.");
    expect(requestErrorMessage(new Error("private-internal-trace"))).toBe(UNCONFIRMED_REQUEST_MESSAGE);
  });
  it("treats a lost answer and a malformed success as unconfirmed, and a timeout as no refusal", async () => {
    const fetch = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(response({wrong: true})); vi.stubGlobal("fetch", fetch);
    for (let attempt = 0; attempt < 2; attempt += 1) await expect(liveRequest({path: "/live/test"}, Shape, signal())).rejects.toMatchObject({status: 502});
    expect(definiteRefusal(new RequestFailed("timeout", 408))).toBe(false);
    expect(definiteRefusal(new RequestFailed("rate limited", 429))).toBe(false);
    expect(definiteRefusal(new RequestFailed("unconfirmed", 502))).toBe(false);
    expect(definiteRefusal(new Error("offline"))).toBe(false);
    expect(losesAccess(new Error("offline"))).toBe(false);
    expect(losesAccess(new RequestFailed("conflict", 409))).toBe(false);
  });
  it("starts no request after its owner aborted", async () => {
    const fetch = vi.fn(); vi.stubGlobal("fetch", fetch);
    const controller = new AbortController(); controller.abort();
    await expect(liveRequest({path: "/live/test"}, Shape, controller.signal)).rejects.toMatchObject({status: 502});
    expect(fetch).not.toHaveBeenCalled();
  });
  it("releases a body when its owner aborts before fetch returns", async () => {
    const owner = new AbortController();
    const cancel = vi.fn();
    const stream = new ReadableStream({cancel});
    vi.stubGlobal("fetch", vi.fn(async () => {owner.abort(); return new Response(stream);}));
    await expect(liveRequest({path: "/live/test"}, Shape, owner.signal)).rejects.toMatchObject({status: 502});
    expect(cancel).toHaveBeenCalledOnce();
    expect(stream.locked).toBe(false);
  });
  it("accepts an empty delete only when its parser permits null, and refuses an empty read", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(response(null, 204)).mockResolvedValueOnce(new Response(null)));
    await expect(liveRequest({path: "/live/test", method: "DELETE"}, z.null(), signal())).resolves.toBeNull();
    await expect(liveRequest({path: "/live/test"}, Shape, signal())).rejects.toMatchObject({status: 502, message: "The response was empty"});
  });
  it("aborts after the body was read but before its answer is handed back", async () => {
    const owner = new AbortController();
    vi.stubGlobal("fetch", vi.fn(async () => new Response(new ReadableStream({start(controller) {
      controller.enqueue(new TextEncoder().encode('{"value":"late"}')); controller.close(); owner.abort();
    }}))));
    await expect(liveRequest({path: "/live/test"}, Shape, owner.signal)).rejects.toMatchObject({status: 502});
  });
  it.each([false, true])("cancels an interrupted response even when cancellation rejects=%s", async (refused) => {
    const started = Promise.withResolvers<void>();
    const cancel = vi.fn(() => refused ? Promise.reject(new Error("cancel refused")) : undefined);
    const stream = new ReadableStream<Uint8Array>({pull() {started.resolve();}, cancel});
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(stream)));
    const owner = new AbortController();
    const pending = liveRequest({path: "/live/test"}, Shape, owner.signal);
    await started.promise;
    // The reader begins after fetch resolves; let its abort handler attach.
    await Promise.resolve(); await Promise.resolve(); owner.abort();
    await expect(pending).rejects.toMatchObject({status: 502});
    expect(cancel).toHaveBeenCalledOnce(); expect(stream.locked).toBe(false);
  });
  it("retries once after Retry-After on 429 UZ-API-001 for GET and non-empty operation_id POST, never for plain or blank operation_id POST", async () => {
    const limited = (retryAfter?: string) => response(
      {error_code: "UZ-API-001", user_message: "Too many requests."},
      429,
      retryAfter === undefined ? {} : {"Retry-After": retryAfter},
    );
    const fetch = vi.fn()
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(response({value: "after-get"}))
      .mockResolvedValueOnce(limited("0.005"))
      .mockResolvedValueOnce(response({value: "after-post"}))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("3600"));
    vi.stubGlobal("fetch", fetch);

    await expect(liveRequest({path: "/live/read"}, Shape, signal())).resolves.toEqual({value: "after-get"});
    await expect(liveRequest({path: "/live/create", method: "POST", body: {operation_id: "0199a0b0-0000-7000-8000-000000000001"}}, Shape, signal())).resolves.toEqual({value: "after-post"});
    await expect(liveRequest({path: "/live/unsafe", method: "POST", body: {text: "once"}}, Shape, signal())).rejects.toMatchObject({status: 429, code: "UZ-API-001"});
    await expect(liveRequest({path: "/live/blank-op", method: "POST", body: {operation_id: "   "}}, Shape, signal())).rejects.toMatchObject({status: 429, code: "UZ-API-001"});
    await expect(liveRequest({path: "/live/read"}, Shape, signal())).rejects.toMatchObject({status: 429, code: "UZ-API-001"});
    await expect(liveRequest({path: "/live/too-long"}, Shape, signal())).rejects.toMatchObject({status: 429, code: "UZ-API-001"});
    expect(fetch).toHaveBeenCalledTimes(9);

    const owner = new AbortController();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(limited("   ")));
    const waiting = liveRequest({path: "/live/abort"}, Shape, owner.signal);
    await new Promise(resolve => setTimeout(resolve, 10));
    owner.abort();
    await expect(waiting).rejects.toMatchObject({status: 502});

    const invalid = new AbortController();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(limited("invalid")));
    const invalidWaiting = liveRequest({path: "/live/invalid-header"}, Shape, invalid.signal);
    await new Promise(resolve => setTimeout(resolve, 10));
    invalid.abort();
    await expect(invalidWaiting).rejects.toMatchObject({status: 502});

    const overflow = new AbortController();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(limited("9".repeat(400))));
    const overflowWaiting = liveRequest({path: "/live/overflow-header"}, Shape, overflow.signal);
    await new Promise(resolve => setTimeout(resolve, 10));
    overflow.abort();
    await expect(overflowWaiting).rejects.toMatchObject({status: 502});

    const zeroAbort = new AbortController();
    vi.stubGlobal("fetch", vi.fn(async () => new Response(new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode('{"error_code":"UZ-API-001"}'));
        controller.close();
        zeroAbort.abort();
      },
    }), {status: 429, headers: {"Retry-After": "0"}})));
    await expect(liveRequest({path: "/live/zero-abort"}, Shape, zeroAbort.signal)).rejects.toMatchObject({status: 502});
  });
});
