/**
 * Proof that a navigation stayed client-side.
 *
 * `page.goto` is a full document load: every React tree remounts and every
 * stream reopens, so a round-trip written with it can never catch a remount.
 * These helpers mark the document (a full load drops the mark) and count the
 * EventSource and direct fetch SSE streams the page opens to one URL, per document.
 */
import type { Page } from "@playwright/test";

const DOCUMENT_MARK = "__softNavigationMark";
const STREAM_AUDIT = "__streamAudit";

export type StreamCount = { created: number; open: number };

const NO_STREAMS: StreamCount = { created: 0, open: 0 };

/** Counts, from the next document on, EventSource and direct fetch streams opened to `streamUrl`. */
export async function auditStream(page: Page, streamUrl: string): Promise<void> {
  const opts = { url: streamUrl, key: STREAM_AUDIT };
  await page.addInitScript(installEventSourceAudit, opts);
  await page.addInitScript(installFetchStreamAudit, opts);
}

function installEventSourceAudit({ url, key }: { url: string; key: string }): void {
  const directUrl = url.replace(/^\/live/, "");
  const matches = (raw: string): boolean => {
    const pathname = new URL(raw, window.location.href).pathname;
    return pathname.endsWith(url) || pathname.endsWith(directUrl);
  };
  const NativeEventSource = window.EventSource;
  const audit = { created: 0, open: 0 };
  class AuditedEventSource extends NativeEventSource {
    private counted: boolean;
    constructor(target: string | URL, init?: EventSourceInit) {
      super(target, init);
      this.counted = matches(String(target));
      if (this.counted) { audit.created += 1; audit.open += 1; }
    }
    close() {
      if (this.counted) { this.counted = false; audit.open -= 1; }
      super.close();
    }
  }
  window.EventSource = AuditedEventSource;
  Reflect.set(window, key, audit);
}

function installFetchStreamAudit({ url, key }: { url: string; key: string }): void {
  const directUrl = url.replace(/^\/live/, "");
  const realFetch = window.fetch.bind(window);
  const readAudit = (): StreamCount | null => {
    const raw: unknown = Reflect.get(window, key);
    return typeof raw === "object" && raw !== null && "created" in raw && "open" in raw ? (raw as StreamCount) : null;
  };
  const auditedFetch = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const pathname = new URL(rawUrl, window.location.href).pathname;
    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
    const audit = method === "GET" && (pathname.endsWith(url) || pathname.endsWith(directUrl)) ? readAudit() : null;
    if (!audit) return realFetch(input, init);
    let open = true;
    audit.created += 1;
    audit.open += 1;
    const close = (): void => { if (open) { open = false; audit.open -= 1; } };
    init?.signal?.addEventListener("abort", close, { once: true });
    return realFetch(input, init).then(
      (res) => { if (!res.ok) close(); return res; },
      (err: unknown) => { close(); throw err; },
    );
  };
  window.fetch = Object.assign(auditedFetch, realFetch);
}

export async function streamCount(page: Page): Promise<StreamCount> {
  const count = await page.evaluate((key) => Reflect.get(window, key) as StreamCount | undefined, STREAM_AUDIT);
  return count ?? NO_STREAMS;
}

/** Marks the current document. A full page load starts a fresh, unmarked one. */
export async function markDocument(page: Page): Promise<void> {
  await page.evaluate((key) => Reflect.set(window, key, true), DOCUMENT_MARK);
}

export function documentIsMarked(page: Page): Promise<boolean> {
  return page.evaluate((key) => Reflect.get(window, key) === true, DOCUMENT_MARK);
}
