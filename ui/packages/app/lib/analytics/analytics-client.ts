// Loaded after consent, identity and idle checks. Leave replay, surveys,
// experiments and exception collection out of the dashboard client.
export { default } from "posthog-js/dist/module.slim";
export { AnalyticsExtensions } from "posthog-js/dist/extension-bundles";
export { sanitizeOutgoingEvent } from "./outgoing";
