import { MAX_RETRY_AFTER_MS } from "@/lib/api/errors";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { cancelResponseBody, directRawFetch, isDirectBrowserApiEligible, readProblemFields } from "@/lib/auth/browser-api";
import { ERROR_CODE } from "@/lib/errors";
import { attachRecoveryListeners, FAST_RECONNECT_ATTEMPTS, retryDelayMs } from "./fleet-stream-reconnect";
import { createSseParser } from "./sse-parser";
import { HEARTBEAT_EVENT, StreamRecoveryWindow } from "./stream-recovery-window";

export const CHAT_CONNECTION_STATUS = {
  CONNECTING: "connecting", LIVE: "live", RECONNECTING: "reconnecting", OFFLINE: "offline", REVOKED: "revoked",
} as const;
export type ChatConnectionStatus = typeof CHAT_CONNECTION_STATUS[keyof typeof CHAT_CONNECTION_STATUS];

// Bounded Retry-After floor for 429 / 503 stream capacity refusals.
const MIN_RETRY_AFTER_MS = 1_000;

type StreamHandle = Readonly<{ close: () => void }>;
type Options = {
  readonly url: string;
  readonly directPath?: string;
  readonly events: readonly string[];
  readonly onFrame: (name: string, data: string) => boolean;
  readonly onOpen: (recovered: boolean) => void;
  readonly onInterrupted: () => void;
  readonly onStatus?: (status: ChatConnectionStatus) => void;
  readonly onHeartbeat?: () => void;
};

/** One owned connection, silence deadline and reconnect policy for either chat purpose. */
export class ChatConnection {
  readonly #window = new StreamRecoveryWindow();
  readonly #allowedEvents: ReadonlySet<string>;
  #source: StreamHandle | null = null;
  #retryTimer: ReturnType<typeof setTimeout> | null = null;
  #detach: (() => void) | null = null;
  #attempts = 0;
  #opened = false;
  #interrupted = false;
  #closed = false;
  #status: ChatConnectionStatus = CHAT_CONNECTION_STATUS.CONNECTING;

  constructor(private readonly options: Options) {
    this.#allowedEvents = new Set(options.events);
  }
  #isDisposed(): boolean { return this.#closed; }

  start(): void {
    if (this.#closed || this.#source !== null || this.#retryTimer !== null) return;
    if (typeof document !== "undefined" && typeof window !== "undefined") {
      this.#detach ??= attachRecoveryListeners({
        hasConnection: () => this.#source !== null && !this.#window.isStale(),
        recover: () => this.#recover(),
      });
    }
    this.#open();
  }

  retry(): void {
    if (this.#closed) return;
    if (this.#source !== null) this.options.onInterrupted();
    if (this.#isDisposed()) return;
    this.#interrupted ||= this.#source !== null && this.#opened;
    this.#disposeSource();
    this.#attempts = 0;
    this.#report(this.#status === CHAT_CONNECTION_STATUS.CONNECTING ? CHAT_CONNECTION_STATUS.CONNECTING : CHAT_CONNECTION_STATUS.RECONNECTING);
    this.#open();
  }

  close(): void {
    this.#closed = true;
    this.#disposeSource();
    this.#detach?.(); this.#detach = null;
  }

  setKeepAliveMs(keepAliveMs: number): void {
    this.#window.setKeepAliveMs(keepAliveMs);
  }

  silenceTimeoutMs(): number {
    return this.#window.silenceTimeoutMs();
  }

  #recover(): void {
    if (this.#source) {this.options.onInterrupted(); this.#interrupted = true;}
    if (this.#isDisposed()) return;
    if (this.#retryTimer !== null) clearTimeout(this.#retryTimer);
    this.#retryTimer = null;
    this.#source?.close(); this.#source = null;
    // Browser wake accelerates the existing recovery; it does not renew its grace period.
    if (this.#status === CHAT_CONNECTION_STATUS.OFFLINE) this.#report(CHAT_CONNECTION_STATUS.RECONNECTING);
    this.#open();
  }

  #open(): void {
    if (this.#closed) return;
    if (this.options.directPath && isDirectBrowserApiEligible()) {
      this.#openDirect(this.options.directPath);
      return;
    }
    this.#openEventSource();
  }

  #openDirect(directPath: string): void {
    const controller = new AbortController();
    const handle: StreamHandle = { close: () => controller.abort() };
    this.#source = handle;
    const current = (): boolean => !this.#closed && this.#source === handle;
    const fail = (): void => { if (current()) this.#failed(); };
    this.#window.connecting(fail);

    void (async () => {
      let res: Response | null;
      const init: RequestInit = { method: "GET", cache: "no-store", signal: controller.signal, headers: { Accept: "text/event-stream" } };
      try { res = await directRawFetch(directPath, init); }
      catch { fail(); return; }
      if (!current()) { void cancelResponseBody(res); return; }
      if (!res) {
        // Direct source unavailable (e.g., signed out or non-canonical origin): fall back to same-origin EventSource.
        this.#source = null;
        this.#openEventSource();
        return;
      }
      if (res.status === 403) {
        const problem = readProblemFields(await res.json().catch(() => null));
        if (!current()) return;
        if (problem.error_code === ERROR_CODE.AUTH_FORBIDDEN) {
          this.options.onFrame(FRAME_KIND.ACCESS_REVOKED, "");
          if (current()) { this.close(); this.#report(CHAT_CONNECTION_STATUS.REVOKED); }
          return;
        }
        this.#failed();
        return;
      }
      if (!res.ok || !res.body) {
        const retryAfterMs = res.status === 429 || res.status === 503
          ? parseRetryAfterMs(res.headers.get("retry-after"))
          : undefined;
        void cancelResponseBody(res);
        this.#failed(retryAfterMs);
        return;
      }
      this.#markOpened(fail);
      if (!current()) { void cancelResponseBody(res); return; }
      const parser = createSseParser((name, data) => this.#dispatchParsed(name, data, current, fail));
      const reader = res.body.getReader();
      try {
        while (current()) {
          const { done, value } = await reader.read();
          if (done) break;
          parser.feed(value);
        }
      } catch {
        fail();
        return;
      } finally {
        reader.releaseLock();
      }
      fail();
    })();
  }

  #openEventSource(): void {
    let source: EventSource;
    try { source = new EventSource(this.options.url); }
    catch { this.#failed(); return; }
    const handle: StreamHandle = { close: () => source.close() };
    this.#source = handle;
    const current = (): boolean => !this.#closed && this.#source === handle;
    const fail = (): void => { if (current()) this.#failed(); };
    source.onopen = () => { if (current()) this.#markOpened(fail); };
    const frame = (name: string, data: string): void => {
      if (!current()) return;
      if (this.options.onFrame(name, data) && current()) this.#received(fail);
    };
    for (const name of this.options.events) {
      source.addEventListener(name, (event: MessageEvent<string>) => frame(name, event.data));
    }
    source.onmessage = (event) => frame("message", event.data);
    source.addEventListener(HEARTBEAT_EVENT, () => {
      if (!current()) return;
      this.#received(fail);
      if (current()) this.options.onHeartbeat?.();
    });
    source.onerror = fail;
    this.#window.connecting(fail);
  }

  #markOpened(fail: () => void): void {
    this.#window.opened(fail);
    const recovered = this.#opened || this.#interrupted;
    this.#opened = true; this.#interrupted = false;
    this.options.onOpen(recovered);
  }

  #dispatchParsed(name: string, data: string, current: () => boolean, fail: () => void): void {
    if (!current()) return;
    if (name === HEARTBEAT_EVENT) {
      this.#received(fail);
      if (current()) this.options.onHeartbeat?.();
      return;
    }
    if (name !== "message" && !this.#allowedEvents.has(name)) return;
    if (this.options.onFrame(name, data) && current()) this.#received(fail);
  }

  #received(fail: () => void): void {
    this.#window.received(fail);
    if (this.#window.isStable()) this.#attempts = 0;
    if (this.#status !== CHAT_CONNECTION_STATUS.LIVE) this.#report(CHAT_CONNECTION_STATUS.LIVE);
  }

  #failed(retryAfterMs?: number): void {
    this.options.onInterrupted();
    if (this.#isDisposed()) return;
    this.#source?.close(); this.#source = null;
    this.#interrupted = true;
    if (this.#window.isStable()) this.#attempts = 0;
    this.#attempts += 1;
    this.#retryTimer = setTimeout(() => {
      this.#retryTimer = null;
      // Avoid spending reconnect requests in a hidden tab; visibilitychange
      // recovery reconnects immediately when the tab returns to the foreground.
      if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
      this.#open();
    }, retryAfterMs ?? retryDelayMs(this.#attempts));
    // An observer can synchronously retry or close, cancelling this timer.
    this.#window.reportLoss(() => this.#report(this.#attempts > FAST_RECONNECT_ATTEMPTS
      ? CHAT_CONNECTION_STATUS.OFFLINE : CHAT_CONNECTION_STATUS.RECONNECTING));
  }

  #report(status: ChatConnectionStatus): void {
    this.#status = status;
    this.options.onStatus?.(status);
  }

  #disposeSource(): void {
    if (this.#retryTimer !== null) clearTimeout(this.#retryTimer);
    this.#retryTimer = null;
    this.#window.dispose();
    this.#source?.close(); this.#source = null;
  }
}

function parseRetryAfterMs(header: string | null): number | undefined {
  if (!header) return undefined;
  const seconds = Number(header.trim());
  if (!Number.isFinite(seconds) || seconds <= 0) return undefined;
  return Math.min(MAX_RETRY_AFTER_MS, Math.max(MIN_RETRY_AFTER_MS, Math.round(seconds * 1_000)));
}
