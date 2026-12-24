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
const AUTHORITY_PREFIX = "://";

function parseWebUrl(raw: unknown): URL | null {
  if (typeof raw !== "string" || raw.length === 0 || DISALLOWED_CHARS.test(raw)) return null;
  const schemeEnd = raw.indexOf(AUTHORITY_PREFIX);
  if (schemeEnd <= 0) return null;
  const rest = raw.slice(schemeEnd + AUTHORITY_PREFIX.length);
  const authorityEnd = rest.search(/[/?#]/u);
  const authority = authorityEnd === -1 ? rest : rest.slice(0, authorityEnd);
  if (authority.includes("@")) return null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    if (parsed.username !== "" || parsed.password !== "") return null;
    return parsed;
  } catch {
    return null;
  }
}

export function matchesFetchedPageUrl(searchUrl: string, fetchedUrl: unknown): boolean {
  const searched = parseWebUrl(searchUrl);
  const fetched = parseWebUrl(fetchedUrl);
  if (!searched || !fetched) return false;
  if (searched.protocol === fetched.protocol) return searched.href === fetched.href;
  if (searched.protocol !== "http:" || searched.port !== fetched.port) return false;
  searched.protocol = "https:";
  return searched.href === fetched.href;
}
