// Builds the URL Clerk's middleware sends unauthenticated requests to: our
// embedded `/sign-in` page, carrying the intended destination on `redirect_url`
// so a completed sign-in returns there instead of dropping the deep-link. Kept
// pure (strings in, string out) so the redirect_url rule is unit-testable
// without mocking Clerk's `clerkMiddleware`/`auth.protect`.

/** Embedded sign-in route. Clerk's hosted Account Portal is bypassed — see `proxy.ts`. */
export const SIGN_IN_PATH = "/sign-in";

/** Transient query parameter Clerk's development instance attaches across origins. */
export const CLERK_DEV_BROWSER_JWT_PARAM = "__clerk_db_jwt";

/** Query param `<SignIn>` reads to return the user to their intended page post-auth. */
const REDIRECT_URL_PARAM = "redirect_url";
const SAME_ORIGIN_BASE = "https://same-origin.invalid";

/**
 * Collapses a destination to `/` unless it is an unambiguously same-origin
 * absolute path, and strips Clerk's transient development-browser token so
 * `redirect_url` never re-triggers a `dev-browser-sync` bounce on soft
 * navigation. Protocol-relative (`//evil.example`), backslash-tricked
 * (`/\evil.example`), or tab-stripped (`/\t/evil.example`) authorities resolve
 * off-origin in WHATWG URL parsing and collapse to `/`.
 */
function sameOriginDestination(destination: string): string {
  if (!destination.startsWith("/")) return "/";
  if (destination.startsWith("//") || destination.startsWith("/\\")) return "/";
  let parsed: URL;
  try {
    parsed = new URL(destination, SAME_ORIGIN_BASE);
  } catch {
    return "/";
  }
  if (parsed.origin !== SAME_ORIGIN_BASE) return "/";
  if (parsed.searchParams.has(CLERK_DEV_BROWSER_JWT_PARAM)) {
    parsed.searchParams.delete(CLERK_DEV_BROWSER_JWT_PARAM);
  }
  return `${parsed.pathname}${parsed.search}${parsed.hash}`;
}

/**
 * `buildSignInUrl("https://app.dev.agentsfleet.net/w/ws_1/fleets", "/w/ws_1/fleets")`
 * → `https://app.dev.agentsfleet.net/sign-in?redirect_url=%2Fw%2Fws_1%2Ffleets`.
 * `destination` is a relative path (`pathname + search`) so it stays same-origin;
 * `<SignIn>` honors `redirect_url` over its `fallbackRedirectUrl`. A destination
 * that is not an unambiguous same-origin path collapses to root — a completed
 * sign-in must never be steerable off-origin.
 */
export function buildSignInUrl(requestUrl: string, destination: string): string {
  return new URL(signInPath(destination), requestUrl).toString();
}

/**
 * The same sign-in destination as a same-origin path, for a link a page
 * renders: `signInPath("/w/ws_1/fleets/f_1")` →
 * `/sign-in?redirect_url=%2Fw%2Fws_1%2Ffleets%2Ff_1`.
 */
export function signInPath(destination: string): string {
  const query = new URLSearchParams({ [REDIRECT_URL_PARAM]: sameOriginDestination(destination) });
  return `${SIGN_IN_PATH}?${query.toString()}`;
}
