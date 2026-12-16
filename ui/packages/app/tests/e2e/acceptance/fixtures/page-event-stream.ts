/** A fleet's live stream written from the test, on a schedule, into the page's
 * own EventSource or direct fetch SSE stream. On canonical origins direct fetch
 * carries the stream; elsewhere EventSource carries `/live/v1/...`. */
import type { Page } from "@playwright/test";

const PAGE_KEY = "__pageEventStream";
const OPENED_BINDING = "__pageEventStreamOpened";

export type TimedFrame = { afterMs: number; body: string };

export type ScheduledStream = {
  /** Resolves once the page has opened the stream. */
  connected: Promise<void>;
  /** Writes these frames in order, each after its delay; resolves after the last. */
  send: (frames: readonly TimedFrame[]) => Promise<void>;
  /** Fails the page's stream, and every reconnect after it, as an outage would. */
  drop: () => Promise<void>;
};

type ActiveStream = { deliver: (body: string) => void; drop: () => void; isOpen: () => boolean };
type PageRegistry = {
  active: ActiveStream[];
  dropped: boolean;
  matches: (pathname: string) => boolean;
  notifyOpened: () => void;
  deliver: (bodies: readonly string[]) => void;
  drop: () => void;
};

export async function pageEventStream(page: Page, streamPath: string): Promise<ScheduledStream> {
  const connected = Promise.withResolvers<void>();
  await page.exposeFunction(OPENED_BINDING, () => connected.resolve());
  const opts = { path: streamPath, key: PAGE_KEY, opened: OPENED_BINDING };
  await page.addInitScript(installStreamRegistry, opts);
  await page.addInitScript(installEventSourceStandIn, opts);
  await page.addInitScript(installFetchStandIn, opts);
  return Object.freeze({
    connected: connected.promise,
    send: async (frames: readonly TimedFrame[]) => {
      for (const batch of batchesOf(frames)) {
        await new Promise((resolve) => setTimeout(resolve, batch.afterMs));
        await page.evaluate(deliverOnPage, { key: PAGE_KEY, bodies: batch.bodies });
      }
    },
    drop: async () => {
      await page.evaluate(dropOnPage, PAGE_KEY);
    },
  });
}

function deliverOnPage({ key, bodies }: { key: string; bodies: readonly string[] }): void {
  const reg: unknown = Reflect.get(window, key);
  if (typeof reg === "object" && reg !== null && "deliver" in reg && typeof reg.deliver === "function") {
    reg.deliver(bodies);
  }
}

function dropOnPage(key: string): void {
  const reg: unknown = Reflect.get(window, key);
  if (typeof reg === "object" && reg !== null && "drop" in reg && typeof reg.drop === "function") {
    reg.drop();
  }
}

// Frames due at once travel together, as they would in one network read.
function batchesOf(frames: readonly TimedFrame[]): { afterMs: number; bodies: string[] }[] {
  const batches: { afterMs: number; bodies: string[] }[] = [];
  for (const frame of frames) {
    const last = batches.at(-1);
    if (last !== undefined && frame.afterMs === 0) last.bodies.push(frame.body);
    else batches.push({ afterMs: frame.afterMs, bodies: [frame.body] });
  }
  return batches;
}

function installStreamRegistry({ path, key, opened }: { path: string; key: string; opened: string }): void {
  const directPath = path.replace(/^\/live/, "");
  const registry: PageRegistry = {
    active: [],
    dropped: false,
    matches: (pathname) => pathname === path || pathname === directPath,
    notifyOpened: () => {
      const fn: unknown = Reflect.get(window, opened);
      if (typeof fn === "function") fn();
    },
    deliver: (bodies) => {
      const stream = registry.active.findLast((candidate) => candidate.isOpen());
      if (stream === undefined) return;
      for (const body of bodies) stream.deliver(body);
    },
    drop: () => {
      registry.dropped = true;
      for (const stream of registry.active) stream.drop();
    },
  };
  Reflect.set(window, key, registry);
}

function installEventSourceStandIn({ key }: { path: string; key: string; opened: string }): void {
  const raw: unknown = Reflect.get(window, key);
  if (typeof raw !== "object" || raw === null || !("active" in raw) || !("matches" in raw) || !("notifyOpened" in raw)) return;
  const registry = raw as PageRegistry;
  const Real = window.EventSource;
  type Handler = ((event: Event) => void) | null;
  class StandIn extends EventTarget {
    readonly url: string;
    readonly withCredentials = false;
    readyState: number = Real.CONNECTING;
    onopen: Handler = null;
    onmessage: Handler = null;
    onerror: Handler = null;
    constructor(url: string) { super(); this.url = url; }
    close(): void { this.readyState = Real.CLOSED; }
    fire(event: Event, handler: Handler): void { this.dispatchEvent(event); handler?.call(this, event); }
  }
  const fail = (stream: StandIn): void => { stream.readyState = Real.CLOSED; stream.fire(new Event("error"), stream.onerror); };
  function EventSourceWithStandIn(url: string | URL, init?: EventSourceInit): EventSource {
    const target = new URL(String(url), window.location.href);
    if (!registry.matches(target.pathname)) return new Real(url, init);
    const stream = new StandIn(target.href);
    registry.active.push({
      isOpen: () => stream.readyState === Real.OPEN,
      deliver: (body) => {
        const type = /^event: (.*)$/m.exec(body)?.[1] ?? "message";
        const data = body.split("\n").filter((l) => l.startsWith("data: ")).map((l) => l.slice(6)).join("\n");
        stream.fire(new MessageEvent(type, { data }), type === "message" ? stream.onmessage : null);
      },
      drop: () => { if (stream.readyState !== Real.CLOSED) fail(stream); },
    });
    setTimeout(() => {
      if (stream.readyState === Real.CLOSED) return;
      if (registry.dropped) { fail(stream); return; }
      stream.readyState = Real.OPEN;
      stream.fire(new Event("open"), stream.onopen);
      registry.notifyOpened();
    });
    return stream as unknown as EventSource;
  }
  Object.assign(EventSourceWithStandIn, { CONNECTING: Real.CONNECTING, OPEN: Real.OPEN, CLOSED: Real.CLOSED });
  EventSourceWithStandIn.prototype = Real.prototype;
  window.EventSource = EventSourceWithStandIn as unknown as typeof EventSource;
}

function installFetchStandIn({ key }: { path: string; key: string; opened: string }): void {
  const raw: unknown = Reflect.get(window, key);
  if (typeof raw !== "object" || raw === null || !("active" in raw) || !("matches" in raw) || !("notifyOpened" in raw)) return;
  const registry = raw as PageRegistry;
  const realFetch = window.fetch.bind(window);
  const enc = new TextEncoder();
  const fetchWithStandIn = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const target = new URL(rawUrl, window.location.href);
    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
    if (method !== "GET" || !registry.matches(target.pathname)) return realFetch(input, init);
    if (registry.dropped) return Promise.reject(new Error("stream dropped"));
    let open = true;
    let ctrl: ReadableStreamDefaultController<Uint8Array> | null = null;
    const body = new ReadableStream<Uint8Array>({
      start(controller) { ctrl = controller; },
      cancel() { open = false; ctrl = null; },
    });
    init?.signal?.addEventListener("abort", () => { open = false; ctrl = null; }, { once: true });
    registry.active.push({
      isOpen: () => open && ctrl !== null,
      deliver: (chunk) => { if (open && ctrl) ctrl.enqueue(enc.encode(chunk)); },
      drop: () => {
        if (!open || !ctrl) return;
        open = false;
        const c = ctrl;
        ctrl = null;
        try { c.error(new Error("stream dropped")); } catch { /* already closed */ }
      },
    });
    setTimeout(() => registry.notifyOpened());
    return Promise.resolve(new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } }));
  };
  window.fetch = Object.assign(fetchWithStandIn, realFetch);
}
