const plug = "M14 4v5m4-5v5m-6 0h8v3a4 4 0 0 1-4 4v2a3 3 0 0 1-3 3H8a4 4 0 0 1 0-8h1M12 9v3a4 4 0 0 0 4 4";
const paths = new Map([
  ["pushover", "M5 17h14l-1.5-3V9a5.5 5.5 0 0 0-11 0v5ZM10 20q2 2 4 0"],
  ["apollo", "M4 20v-2a6 6 0 0 1 12 0v2M10 4a4 4 0 1 0 .01 0Zm7 1q6 3 0 7m1 2q3 1 3 6"],
  ["attio", "M8 6h13M8 12h13M8 18h13M3 6h.5M3 12h.5M3 18h.5"],
  ["buffer", "M3 10 21 3l-7 18-3-8Zm8 3L21 3"],
  ["clay", "M2 8 12 3l10 5-10 5ZM2 12l10 5 10-5M2 16l10 5 10-5"],
  ["hubspot", "M5 7v10M5 12h7q5 0 5-5m-12 0a2 2 0 1 0 0-4 2 2 0 0 0 0 4m0 10a2 2 0 1 0 .01 0ZM17 7a2 2 0 1 0 .01-4A2 2 0 0 0 17 7Z"],
  ["x", "M3 4h5l13 16h-5ZM20 4l-6 7m-4 3-6 6"],
  ["github", "M6 7.5v9m12-8C18 16 6 10 6 16M6 2.5a2.5 2.5 0 1 0 .01 0ZM6 16.5a2.5 2.5 0 1 0 .01 0ZM18 3.5a2.5 2.5 0 1 0 .01 0Z"],
  ["linear", "M3 12a9 9 0 1 1 9 9Zm1-5 13 13M3 16l5 5"],
  ["slack", "M10 3 6 21M18 3l-4 18M4 9h17M3 15h17"],
  ["jira", "M3 5h18v5a2 2 0 0 0 0 4v5H3v-5a2 2 0 0 0 0-4ZM14 5v3m0 3v2m0 3v3"],
  ["zoho", "M3 15v-4a9 9 0 0 1 18 0v6q0 4-5 4h-4M3 11h4v6H5q-2 0-2-2m18-4h-4v6h4"],
  ["grafana", "M12 2v3m-7 1 2 2m-5 5h3m1 7 2-3m11-12-2 3m5 5h-2M15 14a3 3 0 1 1-5-3c5-5 13 4 6 9C9 25 1 15 7 8c5-6 14-2 13 6"],
  ["elastic", "M4 9a8 8 0 0 1 14-3l-4 3ZM3 12h12m-7 3h12a8 8 0 0 1-14 3l4-3M19 10l2 2-2 2"],
  ["datadog", "M7 8 3 12V5l5-2 4 2 5-2 4 2v7l-4-4v8l-5 5-5-5ZM10 11v1m4-1v1m-3 3h2l-1 1Z"],
  ["sentry", "M3 16l-1 3h4q0-4-2-5l2-4q5 3 5 9h4q0-8-7-12l3-5 11 17h-4"],
  ["notion", "M4 5 17 3l3 3v14H5L3 6l2 1 15-1M9 16V10l7 6v-6"],
]);

// Match stable catalog IDs and user-chosen server slugs. Artwork never decides access.
// The tile shares ProviderMark's styles, not its code, so an app list does not load the model artwork.
export function ServiceMark({service, state}: {service: string; state?: "sign-in" | "failed"}) {
  const key = service.toLowerCase().replace(/-mcp$/, "").replace(/^elasticsearch$/, "elastic");
  const path = paths.get(key) ?? plug;
  return <span data-slot="provider-mark" data-provider={key} className={state ? "service-mark " + state : "service-mark"} aria-hidden="true">
    <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
      strokeLinecap="round" strokeLinejoin="round"><path d={path} /></svg>
  </span>;
}
