import { filterAuthenticationEvent, isPlainRecord, isSensitiveAuthUrl, onAuthenticationRoute, stripUrlQueryAndHash } from "./auth-privacy";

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

// Loaded after consent, identity and idle checks. Leave replay, surveys,
// experiments and exception collection out of the dashboard client.
export { default } from "posthog-js/dist/module.slim";
export { AnalyticsExtensions } from "posthog-js/dist/extension-bundles";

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

// Scrubs SDK-enriched referrer, session-entry, campaign, DOM text, and URL
// query/hash fields (including nested `properties.$set` / `$set_once`) before
// auth-route filtering so a `/sign-in` referrer or landing query never leaks
// or drops dashboard telemetry while genuine auth-route events remain blocked.
export function sanitizeOutgoingEvent<T>(event: T): T | null {
  if (onAuthenticationRoute()) return null;
  if (isPlainRecord(event)) {
    const props = event.properties;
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
