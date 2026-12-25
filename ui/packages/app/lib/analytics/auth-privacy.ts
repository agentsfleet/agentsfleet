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
  error_message?: string;
  reason?: string;
  visibility?: string;
  source_kind?: string;
  outcome?: string;
};

const ALLOWED_PROP_KEYS = new Set<keyof AnalyticsProps>([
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
  "error_message",
  "reason",
  "visibility",
  "source_kind",
  "outcome",
]);

export function sanitizeProps(properties: Partial<AnalyticsProps>): Record<string, AnalyticsValue> {
  const out: Record<string, AnalyticsValue> = {};
  const entries = Object.entries(properties) as Array<[string, AnalyticsValue | undefined]>;
  for (const [key, value] of entries) {
    const typedKey = key as keyof AnalyticsProps;
    if (!ALLOWED_PROP_KEYS.has(typedKey) || value == null) continue;
    if (typeof value === "boolean" || typeof value === "number") {
      out[key] = value;
      continue;
    }
    const safeValue = String(value).trim();
    if (safeValue.length > 0) out[key] = safeValue;
  }
  return out;
}

const AUTH_ROUTE = /(?:^|\/)(?:oauth|sign-in|sign-up)(?:\/|[?#]|$)/;
// A URL nested in a redirect parameter arrives encoded once per hop; two
// passes reach the sign-in and CLI login links, which nest one level deep.
const MAX_DECODE_PASSES = 2;

const STRIPPED_EVENT_KEYS = [
  "$referrer",
  "$referring_domain",
  "$session_entry_referrer",
  "$session_entry_referring_domain",
  "$initial_referrer",
  "$initial_referring_domain",
  "$initial_current_url",
  "$initial_pathname",
  "$el_text",
  "utm_source",
  "utm_medium",
  "utm_campaign",
  "utm_content",
  "utm_term",
] as const;

const URL_EVENT_KEYS = ["$current_url", "$pathname", "path"] as const;

// Hardened SDK defaults: disable remote flags, session replay, external script
// injection, referrer/campaign persistence, and raw DOM text/attribute capture
// so browser telemetry cannot leak chat text, credentials, or drop post-login
// events via `/sign-in` referrers.
export const POSTHOG_PRIVACY_OPTIONS = Object.freeze({
  advanced_disable_flags: true,
  disable_session_recording: true,
  disable_external_dependency_loading: true,
  save_referrer: false,
  save_campaign_params: false,
  mask_all_text: true,
  mask_all_element_attributes: true,
});

export function isSensitiveAuthUrl(value: string): boolean {
  let decoded = value;
  for (let pass = 0; pass < MAX_DECODE_PASSES; pass++) {
    if (AUTH_ROUTE.test(decoded)) return true;
    try { decoded = decodeURIComponent(decoded); } catch { return false; }
  }
  return AUTH_ROUTE.test(decoded);
}

export function onAuthenticationRoute(): boolean {
  return typeof window !== "undefined" && isSensitiveAuthUrl(window.location.pathname);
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

function stripUrlQueryAndHash(raw: string): string {
  try {
    const parsed = new URL(raw);
    return `${parsed.origin}${parsed.pathname}`;
  } catch {
    const cut = raw.search(/[?#]/);
    return cut === -1 ? raw : raw.slice(0, cut);
  }
}

function scrubRecordInPlace(bag: unknown): boolean {
  if (typeof bag !== "object" || bag === null || Array.isArray(bag)) return true;
  const record = bag as Record<string, unknown>;
  for (const key of STRIPPED_EVENT_KEYS) {
    if (Object.hasOwn(record, key)) delete record[key];
  }
  for (const key of URL_EVENT_KEYS) {
    const raw = record[key];
    if (typeof raw !== "string") continue;
    if (isSensitiveAuthUrl(raw)) return false;
    record[key] = stripUrlQueryAndHash(raw);
  }
  return true;
}

// Scrubs SDK-enriched referrer, campaign, DOM text, and URL query/hash fields
// before auth-route filtering so a `/sign-in` referrer never drops dashboard
// telemetry while genuine auth-route events remain blocked.
export function sanitizeOutgoingEvent<T>(event: T): T | null {
  if (onAuthenticationRoute()) return null;
  if (typeof event === "object" && event !== null) {
    const envelope = event as Record<string, unknown>;
    if (!scrubRecordInPlace(envelope.properties)) return null;
    if (!scrubRecordInPlace(envelope.$set)) return null;
    if (!scrubRecordInPlace(envelope.$set_once)) return null;
  }
  return filterAuthenticationEvent(event);
}
