import type { EventProps } from "../lib/analytics/events";
import posthog from "posthog-js/dist/module.slim.no-external";
import { EVENTS, EVENT_PROP_KEYS } from "../lib/analytics/events";

declare const ORBIT_CONFIG: { host: string; key: string };

const INGEST_KEYS = ["token", "distinct_id", "$insert_id", "$process_person_profile"];
const ALLOWED_KEYS = new Map<string, ReadonlySet<string>>(
  [EVENTS.orbit_opened, EVENTS.orbit_started, EVENTS.orbit_completed].map(name =>
    [name, new Set([...INGEST_KEYS, ...EVENT_PROP_KEYS[name]])]),
);

export function trackOrbit() {
  const source = location.hash === "#account-menu" ? "account_menu" : "direct";
  // Orbit has no URL state. Keep shared links clean and parameters out of SDK storage.
  if (location.search || location.hash) history.replaceState(null, "", location.pathname);

  posthog.init(ORBIT_CONFIG.key, {
    api_host: ORBIT_CONFIG.host,
    persistence: "localStorage",
    persistence_name: "orbit_" + ORBIT_CONFIG.key,
    save_referrer: false,
    store_google: false,
    person_profiles: "never",
    autocapture: false,
    request_batching: false,
    capture_pageview: false,
    capture_pageleave: false,
    disable_session_recording: true,
    advanced_disable_flags: true,
    before_send(event) {
      const allowed = ALLOWED_KEYS.get(event.event);
      if (!allowed) return null;
      // Strip SDK enrichment (including initial URLs and referrers) at the wire boundary.
      event.properties = Object.fromEntries(Object.entries(event.properties).filter(([key]) => allowed.has(key)));
      delete event.$set;
      delete event.$set_once;
      delete event.$unset;
      return event;
    },
  });

  posthog.capture(EVENTS.orbit_opened, { source });
  let startedAt: number | undefined;
  return (event: Event, at: number) => {
    if (event.type === "orbit-start") {
      startedAt = at;
      posthog.capture(EVENTS.orbit_started, { source });
      return;
    }
    if (startedAt === undefined || !(event instanceof CustomEvent)) return;
    if (!Number.isSafeInteger(event.detail) || event.detail < 0) return;
    const props: EventProps["orbit_completed"] = {
      source, score: event.detail, duration_ms: Math.round(at - startedAt),
    };
    startedAt = undefined;
    posthog.capture(EVENTS.orbit_completed, props);
  };
}
