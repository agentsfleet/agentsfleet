// GET-based Server-Sent Events consumer.
//
// The turn stream endpoint is GET. We consume frames via fetch +
// ReadableStream, which lets us set Authorization headers (the native
// EventSource API can not). A POST-based mirror module once sat beside
// this one for the execute proxy; that caller and its module are gone,
// so this is the only stream transport the client has.
//
// Each parsed frame is `{ id, type, data }` where `data` has been
// JSON.parse()'d if possible. Lines starting with `:` are comments
// (heartbeats) and skipped.

import { ApiError, readProblemDetails, type FetchImpl } from "./http.ts";
import { isRecord } from "./guards.ts";

const MESSAGE_KEY = "message";

export interface SseFrame {
  id: string | null;
  type: string;
  data: unknown;
}

export interface StreamGetOptions {
  timeoutMs?: number;
  idleTimeoutMs?: number;
  fetchImpl?: FetchImpl;
  signal?: AbortSignal;
  // Fires once when the response headers are accepted and the body stream
  // exists. The server subscribes to the activity channel before it writes
  // SSE headers, so this callback firing means the subscription is live.
  onOpen?: () => void;
}

// onEvent may return `false` to stop the stream early. Any other value
// (including undefined) lets the loop continue.
export type StreamGetCallback = (event: SseFrame) => boolean | void;

export async function streamGet(
  url: string,
  headers: Record<string, string>,
  onEvent: StreamGetCallback,
  options: StreamGetOptions = {},
): Promise<void> {
  const timeoutMs = options.timeoutMs;
  const fetchImpl: FetchImpl | undefined = options.fetchImpl ?? (globalThis.fetch as FetchImpl | undefined);
  if (typeof fetchImpl !== "function") {
    throw new ApiError("fetch is unavailable", { code: "NO_FETCH" });
  }

  const ctrl = new AbortController();
  const externalSignal = options.signal;
  const signal = externalSignal ? AbortSignal.any([externalSignal, ctrl.signal]) : ctrl.signal;
  const timer = timeoutMs !== undefined && timeoutMs > 0 ? setTimeout(() => ctrl.abort(), timeoutMs) : null;
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  const resetIdle = () => {
    const ms = options.idleTimeoutMs;
    if (ms && ms > 0) {
      clearTimeout(idleTimer);
      idleTimer = setTimeout(() => ctrl.abort(), ms);
    }
  };

  try {
    const res = await fetchImpl(url, {
      method: "GET",
      headers: { ...headers, Accept: "text/event-stream" },
      signal,
    });
    if (!res.ok) {
      const text = await res.text();
      let json: unknown = null;
      try { json = JSON.parse(text); } catch { /* ignore */ }
      const problem = readProblemDetails(json);
      const errorCode = problem.code ?? `HTTP_${res.status}`;
      const message = problem.message ?? res.statusText ?? "stream request failed";
      throw new ApiError(message, { status: res.status, code: errorCode, body: json ?? text });
    }

    if (res.body === null) {
      throw new ApiError("response body is not streamable", { code: "NO_STREAM_BODY" });
    }
    options.onOpen?.();
    resetIdle();
    const decoder = new TextDecoder();
    let buf = "";
    let afterCR = false;
    // Async iteration cancels the body on an early return and releases its lock.
    for await (const value of res.body) {
      resetIdle();
      let text = decoder.decode(value, { stream: true });
      if (!text) continue;
      if (afterCR && text.startsWith("\n")) text = text.slice(1);
      afterCR = text.endsWith("\r");
      // Only the last newline can straddle the frame boundary with this chunk.
      const from = Math.max(0, buf.length - 1);
      buf += text.replace(/\r\n?/g, "\n");
      let start = 0;
      for (let end = buf.indexOf("\n\n", from); end !== -1; end = buf.indexOf("\n\n", start)) {
        const event = parseSseFrame(buf.slice(start, end));
        if (event && onEvent(event) === false) return;
        start = end + 2;
      }
      buf = buf.slice(start);
    }
  } catch (err) {
    if (isRecord(err) && (err as { name?: unknown }).name === "AbortError") {
      if (externalSignal?.aborted) return; // user-cancelled, not a timeout
      if (!ctrl.signal.aborted) throw err;
      throw new ApiError(`stream timed out after ${timeoutMs ?? options.idleTimeoutMs}ms`, { status: 408, code: "TIMEOUT" });
    }
    throw err;
  } finally {
    clearTimeout(idleTimer);
    if (timer) clearTimeout(timer);
  }
}

export function parseSseFrame(frame: string): SseFrame | null {
  let id: string | null = null;
  let type: string = MESSAGE_KEY;
  const lines: string[] = [];
  for (const line of frame.split(/\r\n?|\n/)) {
    const colon = line.indexOf(":");
    const field = colon < 0 ? line : line.slice(0, colon);
    const value = colon < 0 ? "" : line.slice(colon + 1).replace(/^ /, "");
    if (field === "id") id = value;
    else if (field === "event") type = value || MESSAGE_KEY;
    else if (field === "data") lines.push(value);
  }
  if (!lines.length) return null;
  const data = lines.join("\n");
  let parsed: unknown = data;
  try { parsed = JSON.parse(data); } catch { /* keep raw */ }
  return { id, type, data: parsed };
}
