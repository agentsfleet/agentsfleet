export type AnalyticsValue = string | number | boolean;

export type AnalyticsProps = {
  source: string;
  surface: string;
  target?: string;
  path?: string;
  user_id?: string;
  email?: string;
  workspace_id?: string;
  workspace_count?: number;
  workspace_plan?: string;
  paused?: boolean;
  has_error?: boolean;
  has_pr_url?: boolean;
  error_code?: string;
  reason?: string;
  visibility?: string;
  source_kind?: string;
  outcome?: string;
};

const ALLOWED_PROP_LIST = [
  "source",
  "surface",
  "target",
  "path",
  "user_id",
  "email",
  "workspace_id",
  "workspace_count",
  "workspace_plan",
  "paused",
  "has_error",
  "has_pr_url",
  "error_code",
  "reason",
  "visibility",
  "source_kind",
  "outcome",
] as const satisfies readonly (keyof AnalyticsProps)[];

const ALLOWED_PROP_KEYS: ReadonlySet<string> = new Set(ALLOWED_PROP_LIST);

const AUTH_ROUTE = /(?:^|\/)(?:oauth|sign-in|sign-up)(?:\/|[?&#]|$)/i;
// A URL nested in a redirect parameter arrives encoded once per hop; two
// passes reach the sign-in and CLI login links, which nest one level deep.
// not a limit: a link nested deeper is left out of usage events whole
const MAX_DECODE_PASSES = 2;

// Hardened SDK defaults: disable remote flags, session replay, external script
// injection, referrer/campaign persistence, URL hash capture, cross-subdomain
// cookies, and raw DOM text/attribute capture so browser telemetry cannot leak
// chat text, credentials, or drop post-login events via `/sign-in` referrers.
export const POSTHOG_PRIVACY_OPTIONS = Object.freeze({
  advanced_disable_flags: true,
  disable_session_recording: true,
  disable_external_dependency_loading: true,
  disable_capture_url_hashes: true,
  persistence: "localStorage" as const,
  save_referrer: false,
  save_campaign_params: false,
  mask_all_text: true,
  mask_all_element_attributes: true,
});

export function sanitizeProps(properties: Partial<AnalyticsProps>): Record<string, AnalyticsValue> {
  const out: Record<string, AnalyticsValue> = {};
  for (const [key, value] of Object.entries(properties)) {
    if (!ALLOWED_PROP_KEYS.has(key)) continue;
    if (typeof value === "boolean") {
      out[key] = value;
      continue;
    }
    if (typeof value === "number") {
      if (Number.isFinite(value)) out[key] = value;
      continue;
    }
    if (typeof value === "string") {
      const safeValue = value.trim();
      if (safeValue.length > 0) out[key] = safeValue;
    }
  }
  return out;
}

export function isSensitiveAuthUrl(value: string): boolean {
  let decoded = value;
  for (let pass = 0; pass < MAX_DECODE_PASSES; pass++) {
    if (AUTH_ROUTE.test(decoded)) return true;
    const next = decodePercentSafe(decoded);
    if (next === decoded) return false;
    decoded = next;
  }
  return AUTH_ROUTE.test(decoded);
}

export function onAuthenticationRoute(): boolean {
  return typeof window !== "undefined" && isSensitiveAuthUrl(window.location.pathname);
}

export function stripUrlQueryAndHash(raw: string): string {
  try {
    const parsed = new URL(raw);
    return `${parsed.origin}${parsed.pathname}`;
  } catch {
    const cut = raw.search(/[?#]/);
    return cut === -1 ? raw : raw.slice(0, cut);
  }
}

// Applied at delivery as well as capture: SDK pageview/pageleave events and
// queued events can outlive navigation from the page that created them.
export function filterAuthenticationEvent<T>(event: T): T | null {
  if (onAuthenticationRoute()) return null;
  const pending: unknown[] = [event];
  const visited = new Set<object>();
  while (pending.length > 0) {
    const value = pending.pop();
    if (typeof value === "string" && isSensitiveAuthUrl(value)) return null;
    if (typeof value !== "object" || value === null || visited.has(value)) continue;
    visited.add(value);
    pending.push(...Object.values(value));
  }
  return event;
}

function decodePercentSafe(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    // Mixed valid and invalid `%` sequences (e.g. `100%&redirect_url=%2Fsign-in`)
    // must still decode valid octets instead of failing open on URIError.
    return value.replace(/%[0-9a-fA-F]{2}/g, (octet) => {
      try { return decodeURIComponent(octet); } catch { return octet; }
    });
  }
}
