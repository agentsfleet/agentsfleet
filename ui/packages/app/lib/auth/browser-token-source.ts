export type BrowserTokenSource = () => Promise<string | null>;
export type BrowserApiConfig = Readonly<{ apiOrigin: string | null; appOrigin: string | undefined }>;

class BrowserAuthState {
  #source: BrowserTokenSource | null = null;
  #config: BrowserApiConfig = readBrowserApiConfig();

  register(source: BrowserTokenSource | null): void {
    this.#source = source;
  }

  readSource(): BrowserTokenSource | null {
    return this.#source;
  }

  config(): BrowserApiConfig {
    return this.#config;
  }

  reloadConfig(): BrowserApiConfig {
    return (this.#config = readBrowserApiConfig());
  }
}

const state = new BrowserAuthState();

/** Registers or clears the active Clerk browser session token source. */
export function registerBrowserTokenSource(source: BrowserTokenSource | null): void {
  state.register(source);
}

/** Returns the active Clerk browser session token source, if mounted. */
export function getBrowserTokenSource(): BrowserTokenSource | null {
  return state.readSource();
}

/** Returns the frozen browser direct-API origin configuration. */
export function getBrowserApiConfig(): BrowserApiConfig {
  return state.config();
}

/** Re-reads `NEXT_PUBLIC_API_URL` / `NEXT_PUBLIC_APP_URL` into the frozen cache (for tests). */
export function reloadBrowserApiConfig(): BrowserApiConfig {
  return state.reloadConfig();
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
