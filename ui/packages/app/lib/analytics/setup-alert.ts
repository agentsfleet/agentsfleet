import { v7 } from "uuid";
import { isPlainRecord } from "./auth-privacy";
import { PUBLIC_ANALYTICS_CONFIG } from "./config";
import { EVENTS, type EventProps } from "./events";
import { setupReportingState } from "./posthog";

export type SetupSender = (signal: AbortSignal) => Promise<"accepted" | "stop" | number>;

const RETRYABLE_STATUS = new Set([404, 408, 429, 500, 502, 503, 504]);

// Browser capture() returns before delivery. Only a receipt for this event
// can change what the setup screen tells the person waiting.
// https://posthog.com/docs/api/capture-v1#per-event-results
// A number is the minimum delay before the next attempt, in milliseconds.
export function setupAlert(subject: string, waitMs: number): SetupSender {
  const {host, key} = PUBLIC_ANALYTICS_CONFIG;
  if (!key) return skipReport;
  let uuid: string;
  let requestId: string;
  try {
    uuid = v7();
    requestId = v7();
  } catch {
    // Without secure random IDs this browser cannot deduplicate a retry.
    return skipReport;
  }
  const timestamp = new Date().toISOString();
  const properties: EventProps["workspace_setup_stalled"] = {wait_ms: waitMs};
  const body = JSON.stringify({created_at: timestamp, batch: [{
    event: EVENTS.workspace_setup_stalled, distinct_id: subject, uuid, timestamp, properties,
  }]});
  let attempt = 0;

  return async signal => {
    const state = setupReportingState(subject);
    if (state === "stop") return "stop";
    if (state === "pending") return 0;
    const response = await fetch(`${host.replace(/\/$/, "")}/i/v1/analytics/events`, {
      method: "POST", credentials: "omit", redirect: "error", referrerPolicy: "no-referrer",
      signal, body, keepalive: true,
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${key}`,
        "PostHog-Sdk-Info": "agentsfleet-dashboard/1.0",
        "PostHog-Request-Id": requestId,
        "PostHog-Attempt": String(++attempt),
        "PostHog-Request-Timestamp": new Date().toISOString(),
      },
    });
    return readReceipt(response, uuid, subject);
  };
}

function skipReport(): Promise<"stop"> {
  return Promise.resolve("stop");
}

async function readReceipt(response: Response, uuid: string, subject: string): ReturnType<SetupSender> {
  const retry = response.headers.get("retry-after");
  const after = !retry ? 0 : /^\d+$/.test(retry) ? Number(retry) * 1000 : Date.parse(retry) - Date.now();
  const delay = Number.isFinite(after) ? after : 0;
  if (response.status !== 200) {
    await response.body?.cancel();
    return RETRYABLE_STATUS.has(response.status) ? delay : "stop";
  }
  const receipt: unknown = await response.json().catch((error: unknown) => {
    if (error instanceof SyntaxError) return null;
    throw error;
  });
  if (!isPlainRecord(receipt) || !isPlainRecord(receipt.results)) return "stop";
  const record = receipt.results[uuid];
  if (!isPlainRecord(record)) return "stop";
  if (record.result === "retry") return delay;
  if (record.result !== "ok" || record.details === "person_processing_disabled") return "stop";
  return setupReportingState(subject) === "contactable" ? "accepted" : "stop";
}
