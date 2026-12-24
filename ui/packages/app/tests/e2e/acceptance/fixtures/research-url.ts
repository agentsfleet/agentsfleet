/**
 * Compares a `web_fetch` URL against the `web_search` URL it came from.
 *
 * `af_egress::policy::locate` refuses plain `http://` requests with
 * `https_required` and rejects URL userinfo, so a fleet fetching an `http://`
 * search hit must upgrade only the scheme to `https://` while preserving host,
 * port, path, query and fragment. Malformed strings, control characters,
 * backslashes, authority `@` / userinfo, non-HTTP(S) schemes, downgrades and
 * host/port/path changes are refused.
 */
// eslint-disable-next-line no-control-regex -- intentionally rejects ASCII C0/DEL and whitespace
const DISALLOWED_CHARS = /[\u0000-\u0020\u007f\\]/u;
const HTTP_AUTHORITY = /^https?:\/\/([^/?#]+)/iu;

export function matchesFetchedPageUrl(searchUrl: string, fetchedUrl: unknown): boolean {
  const searched = parseWebUrl(searchUrl);
  const fetched = parseWebUrl(fetchedUrl);
  if (!searched || !fetched) return false;
  if (searched.protocol === fetched.protocol) return searched.href === fetched.href;
  if (searched.protocol !== "http:" || searched.port !== fetched.port) return false;
  searched.protocol = "https:";
  return searched.href === fetched.href;
}

function parseWebUrl(raw: unknown): URL | null {
  if (typeof raw !== "string" || DISALLOWED_CHARS.test(raw)) return null;
  const match = HTTP_AUTHORITY.exec(raw);
  if (!match?.[1] || match[1].includes("@")) return null;
  try {
    return new URL(raw);
  } catch {
    return null;
  }
}
