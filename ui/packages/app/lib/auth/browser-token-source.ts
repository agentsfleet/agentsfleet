export type BrowserTokenOptions = Readonly<{ skipCache?: boolean }>;
export type BrowserTokenSource = (options?: BrowserTokenOptions) => Promise<string | null>;
export type BrowserApiConfig = Readonly<{ apiOrigin: string | null; appOrigin: string | undefined }>;
export type DirectTarget = Readonly<{
  origin: string;
  getToken: (options?: BrowserTokenOptions) => Promise<string | null>;
}>;

// Bounded wait for Clerk JS SDK hydration on initial page mount so mount-time
// direct API/SSE callers never race `null` nor hang forever if Clerk CDN stalls.
const HYDRATION_WAIT_TIMEOUT_MS = 5_000;

class BrowserAuthState {
  #source: BrowserTokenSource | null = null;
  #hydrating = false;
  #waiters: Array<(source: BrowserTokenSource | null) => void> = [];
  #config: BrowserApiConfig = readBrowserApiConfig();

  beginHydration(): void {
    if (this.#source !== null) return;
    this.#hydrating = true;
  }

  register(source: BrowserTokenSource | null): void {
    this.#source = source;
    this.#hydrating = false;
    if (this.#waiters.length > 0) {
      const pending = this.#waiters.splice(0);
      for (const resolve of pending) resolve(source);
    }
  }

  readSource(): BrowserTokenSource | null {
    return this.#source;
  }

  isHydrating(): boolean {
    return this.#hydrating;
  }

  waitForSource(timeoutMs = HYDRATION_WAIT_TIMEOUT_MS): Promise<BrowserTokenSource | null> {
    if (!this.#hydrating) return Promise.resolve(this.#source);
    return new Promise((resolve) => {
      const finish = (source: BrowserTokenSource | null) => {
        clearTimeout(timer);
        const idx = this.#waiters.indexOf(finish);
        if (idx >= 0) this.#waiters.splice(idx, 1);
        resolve(source);
      };
      const timer = setTimeout(() => {
        this.#hydrating = false;
        finish(this.#source);
      }, timeoutMs);
      this.#waiters.push(finish);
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

/** Awaits Clerk browser hydration if currently loading, then returns the active token source. */
export function waitForBrowserTokenSource(timeoutMs?: number): Promise<BrowserTokenSource | null> {
  return state.waitForSource(timeoutMs);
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

/** Awaits Clerk hydration if active and returns the direct CORS target, else `null`. */
export async function waitForDirectTarget(): Promise<DirectTarget | null> {
  const origin = eligibleApiOrigin();
  const reader = origin ? await state.waitForSource() : null;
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
