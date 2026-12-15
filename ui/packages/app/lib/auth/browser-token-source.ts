export type BrowserTokenSource = () => Promise<string | null>;

let browserTokenSource: BrowserTokenSource | null = null;

/** Registers or clears the active Clerk browser session token source. */
export function registerBrowserTokenSource(source: BrowserTokenSource | null): void {
  browserTokenSource = source;
}

/** Returns the active Clerk browser session token source, if mounted. */
export function getBrowserTokenSource(): BrowserTokenSource | null {
  return browserTokenSource;
}
