// Loaded after consent, identity and idle checks. Leave replay, surveys,
// experiments and exception collection out of the dashboard client.
export { default } from "posthog-js/dist/module.slim";
export { sanitizeOutgoingEvent } from "./outgoing";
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
