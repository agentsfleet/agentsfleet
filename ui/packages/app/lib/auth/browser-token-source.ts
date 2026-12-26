export type BrowserTokenOptions = Readonly<{ skipCache?: boolean }>;
export type BrowserTokenSource = (options?: BrowserTokenOptions) => Promise<string | null>;
export type BrowserApiConfig = Readonly<{ apiOrigin: string | null; appOrigin: string | undefined }>;
export type DirectTarget = Readonly<{
  origin: string;
  getToken: (options?: BrowserTokenOptions) => Promise<string | null>;
}>;

// How long a request that has another way to go waits for sign-in to load
// before it takes that way. Nothing is refused at this point: the live stream
// and every write but one have a same-origin route. A send with files has none,
// so it waits for sign-in instead (`directTargetWhenSignedIn`).
// not a limit: past it, a request goes through the app's own host
const SAME_ORIGIN_AFTER_MS = 5_000;

class BrowserAuthState {
  #source: BrowserTokenSource | null = null;
  #hydrating = false;
  // Sign-in is still loading past the pause: later requests take the other way at once.
  #slow = false;
  readonly #waiters = new Set<() => void>();
  #config: BrowserApiConfig = readBrowserApiConfig();

  beginHydration(): void {
    if (this.#source !== null) return;
    this.#hydrating = true;
  }

  register(source: BrowserTokenSource | null): void {
    this.#source = source;
    this.#hydrating = false;
    this.#slow = false;
    for (const wake of [...this.#waiters]) wake();
  }

  readSource(): BrowserTokenSource | null {
    return this.#source;
  }

  /** True while a request with another way to go should still wait for sign-in. */
  isHydrating(): boolean {
    return this.#hydrating && !this.#slow;
  }

  async sourceOrPause(pauseMs: number): Promise<BrowserTokenSource | null> {
    if (!this.isHydrating()) return this.#source;
    const pause = new AbortController();
    const timer = setTimeout(() => { this.#slow = true; pause.abort(); }, pauseMs);
    try { return await this.#loaded(pause.signal); } finally { clearTimeout(timer); }
  }

  async sourceWhenLoaded(signal: AbortSignal): Promise<BrowserTokenSource | null> {
    return this.#hydrating && !signal.aborted ? this.#loaded(signal) : this.#source;
  }

  #loaded(until: AbortSignal): Promise<BrowserTokenSource | null> {
    return new Promise((resolve) => {
      const wake = () => {
        until.removeEventListener("abort", wake);
        this.#waiters.delete(wake);
        resolve(this.#source);
      };
      until.addEventListener("abort", wake, { once: true });
      this.#waiters.add(wake);
    });
  }

  config(): BrowserApiConfig {
    return this.#config;
  }

  reloadConfig(): BrowserApiConfig {
    return (this.#config = readBrowserApiConfig());
  }
}

const state = new BrowserAuthState();

/** Marks Clerk browser auth as hydrating until `registerBrowserTokenSource` resolves it. */
export function beginBrowserAuthHydration(): void {
  state.beginHydration();
}

/** Registers or clears the active Clerk browser session token source. */
export function registerBrowserTokenSource(source: BrowserTokenSource | null): void {
  state.register(source);
}

/** Returns true while Clerk browser auth is hydrating on initial page mount. */
export function isBrowserAuthHydrating(): boolean {
  return state.isHydrating();
}

/** Re-reads `NEXT_PUBLIC_API_URL` / `NEXT_PUBLIC_APP_URL` into the frozen cache (for tests). */
export function reloadBrowserApiConfig(): BrowserApiConfig {
  return state.reloadConfig();
}

/** Returns true when this browser origin is configured and eligible for direct CORS calls. */
export function isDirectBrowserApiEligible(): boolean {
  return eligibleApiOrigin() !== null;
}

/** Returns the active direct CORS target synchronously if already hydrated, else `null`. */
export function readDirectTargetSync(): DirectTarget | null {
  const origin = eligibleApiOrigin();
  const reader = origin ? state.readSource() : null;
  return origin && reader ? makeDirectTarget(origin, reader) : null;
}

/** The direct CORS target for a request that has a same-origin route too: it
 * waits a moment for sign-in to load, then answers `null` so that route is used. */
export async function waitForDirectTarget(pauseMs = SAME_ORIGIN_AFTER_MS): Promise<DirectTarget | null> {
  const origin = eligibleApiOrigin();
  const reader = origin ? await state.sourceOrPause(pauseMs) : null;
  return origin && reader ? makeDirectTarget(origin, reader) : null;
}

/** The direct CORS target for a request with no other route: it waits until
 * sign-in has loaded or `signal` ends the request. `null` means signed out,
 * cancelled, or a page that may not call the API directly. */
export async function directTargetWhenSignedIn(signal: AbortSignal): Promise<DirectTarget | null> {
  const origin = eligibleApiOrigin();
  const reader = origin ? await state.sourceWhenLoaded(signal) : null;
  return origin && reader ? makeDirectTarget(origin, reader) : null;
}

function eligibleApiOrigin(): string | null {
  const { apiOrigin, appOrigin } = state.config();
  if (!apiOrigin || typeof window === "undefined") return null;
  return isAllowedDirectOrigin(window.location.origin, apiOrigin, appOrigin) ? apiOrigin : null;
}

function makeDirectTarget(origin: string, reader: BrowserTokenSource): DirectTarget {
  return {
    origin,
    getToken: async (options) => {
      try { return await reader(options); } catch { return null; }
    },
  };
}

/** Returns true when `pageOrigin` is permitted to issue direct CORS calls to `apiOrigin`. */
export function isAllowedDirectOrigin(pageOrigin: string, apiOrigin: string, explicitAppOrigin?: string): boolean {
  if (pageOrigin === apiOrigin) return true;
  try {
    const pageUrl = new URL(pageOrigin);
    const apiUrl = new URL(apiOrigin);
    const explicit = explicitAppOrigin?.trim();
    if (explicit && pageUrl.origin === safeOrigin(explicit)) return true;
    return pageUrl.protocol === apiUrl.protocol
      && /^api[.-]/.test(apiUrl.hostname)
      && pageUrl.hostname === apiUrl.hostname.replace(/^api([.-])/, "app$1");
  } catch {
    return false;
  }
}

function safeOrigin(raw: string): string | null {
  try {
    return new URL(raw).origin;
  } catch {
    return null;
  }
}

function readBrowserApiConfig(): BrowserApiConfig {
  const rawApi = process.env.NEXT_PUBLIC_API_URL?.trim().replace(/\/+$/, "");
  const rawApp = process.env.NEXT_PUBLIC_APP_URL?.trim();
  return Object.freeze({ apiOrigin: rawApi || null, appOrigin: rawApp || undefined });
}
