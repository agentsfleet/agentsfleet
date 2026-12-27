import { filterAuthenticationEvent, isSensitiveAuthUrl, onAuthenticationRoute, stripUrlQueryAndHash } from "./auth-privacy";
import { EVENTS } from "./events";

const STRIPPED_EVENT_KEYS: ReadonlySet<string> = new Set([
  "$referrer",
  "$referring_domain",
  "$el_text",
  "$prev_pageview_pathname",
  "$search_engine",
  "ph_keyword",
  "gclid",
  "fbclid",
  "msclkid",
  "dclid",
  "twclid",
  "wbraid",
  "gbraid",
  "gad_source",
  "mc_cid",
  "gclsrc",
  "li_fat_id",
  "igshid",
  "ttclid",
  "rdt_cid",
  "epik",
  "qclid",
  "sccid",
  "oppref",
  "bfcid",
  "irclid",
  "_kx",
]);

const STRIPPED_EVENT_PREFIXES = ["$session_entry_", "$initial_", "utm_"] as const;

const URL_EVENT_KEYS = ["$current_url", "$pathname", "path", "target"] as const;

// Scrubs SDK-enriched referrer, session-entry, campaign, DOM text, and URL
// query/hash fields (including nested `properties.$set` / `$set_once`) before
// auth-route filtering so a `/sign-in` referrer or landing query never leaks
// or drops dashboard telemetry while genuine auth-route events remain blocked.
export function sanitizeOutgoingEvent<T>(event: T): T | null {
  if (onAuthenticationRoute()) return null;
  if (isPlainRecord(event)) {
    const props = event.properties;
    // The SDK enriches events with person, session, route and workspace fields.
    // Count successful setup actions without linking any two to the same user.
    if (event.event === EVENTS.ai_app_setup_used && isPlainRecord(props)) {
      const clean = { ...event };
      for (const key of Object.keys(clean)) {
        if (key !== "event" && key !== "uuid" && key !== "timestamp") delete clean[key];
      }
      return { ...clean, properties: {
        token: props.token, distinct_id: crypto.randomUUID(), $process_person_profile: false,
        $ip: null, app: props.app,
      } };
    }
    if (!scrubRecordInPlace(props)) return null;
    if (isPlainRecord(props)) {
      if (!scrubRecordInPlace(props.$set)) return null;
      if (!scrubRecordInPlace(props.$set_once)) return null;
      // The dashboard sets no `$set_once` person properties; deleting it after
      // auth-URL validation prevents SDK campaign params from leaking onto profiles.
      delete props.$set_once;
    }
    if (!scrubRecordInPlace(event.$set)) return null;
    if (!scrubRecordInPlace(event.$set_once)) return null;
    delete event.$set_once;
  }
  return filterAuthenticationEvent(event);
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function shouldStripKey(key: string): boolean {
  if (STRIPPED_EVENT_KEYS.has(key)) return true;
  return STRIPPED_EVENT_PREFIXES.some((prefix) => key.startsWith(prefix));
}

function scrubRecordInPlace(bag: unknown): boolean {
  if (!isPlainRecord(bag)) return true;
  for (const key of Object.keys(bag)) {
    if (shouldStripKey(key)) delete bag[key];
  }
  for (const key of URL_EVENT_KEYS) {
    const raw = bag[key];
    if (typeof raw !== "string") continue;
    if (isSensitiveAuthUrl(raw)) return false;
    bag[key] = stripUrlQueryAndHash(raw);
  }
  return true;
}
