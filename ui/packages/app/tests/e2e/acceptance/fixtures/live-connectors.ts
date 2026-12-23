/**
 * live-connectors.ts — pure protocol helpers and forged-webhook probes shared
 * by the live-connectors acceptance journey and its unit tests.
 */
import type { PrimeFleet } from "./prime-fleets";
import * as crypto from "node:crypto";
import { z } from "zod";
import { CONNECTOR_SERVICE_JIRA, CONNECTOR_SERVICE_LINEAR, CONNECTOR_SERVICE_SLACK, CONNECTOR_SERVICE_ZOHO } from "./access";

export interface ForgedWebhookCase {
  readonly provider: string;
  readonly path: string;
  readonly allowedErrorCodes: readonly string[];
  readonly buildRequest: (nowSeconds: number) => { readonly headers: Readonly<Record<string, string>>; readonly body: string };
}

type JiraAdfNode = { readonly text?: string; readonly content?: readonly JiraAdfNode[] };

const JiraAdfNodeSchema: z.ZodType<JiraAdfNode> = z.lazy(() =>
  z.object({text: z.string().optional(), content: z.array(JiraAdfNodeSchema).optional()}),
);

/** Zod schema for a Jira REST v3 comment body (plain text or Atlassian Document Format). */
export const JiraCommentBodySchema = z.union([z.string(), JiraAdfNodeSchema]);

export const SIGNATURE_INVALID = "UZ-WH-010";
export const SIGNATURE_UNCONFIGURED = "UZ-WH-020";

/** Deterministic forged-signature probes across all five built-in connectors. */
export const FORGED_WEBHOOK_CASES: readonly ForgedWebhookCase[] = [
  {
    provider: CONNECTOR_SERVICE_SLACK,
    path: `/v1/connectors/${CONNECTOR_SERVICE_SLACK}/events`,
    allowedErrorCodes: [SIGNATURE_INVALID],
    buildRequest: (nowSeconds) => ({
      body: JSON.stringify({type: "event_callback", event: {type: "app_mention", channel: "C000FORGED", text: "<@U000BOT> ping"}}),
      headers: {
        "content-type": "application/json",
        "x-slack-request-timestamp": String(nowSeconds),
        "x-slack-signature": `v0=${crypto.randomBytes(32).toString("hex")}`,
      },
    }),
  },
  {
    provider: "github",
    path: "/v1/ingress/github",
    allowedErrorCodes: [SIGNATURE_INVALID],
    buildRequest: () => ({
      body: JSON.stringify({action: "opened", number: 1, repository: {full_name: "agentsfleet/linkwarden"}}),
      headers: {
        "content-type": "application/json",
        "x-github-event": "pull_request",
        "x-github-delivery": crypto.randomUUID(),
        "x-hub-signature-256": `sha256=${crypto.randomBytes(32).toString("hex")}`,
      },
    }),
  },
  {
    provider: CONNECTOR_SERVICE_LINEAR,
    path: `/v1/connectors/${CONNECTOR_SERVICE_LINEAR}/events`,
    allowedErrorCodes: [SIGNATURE_INVALID, SIGNATURE_UNCONFIGURED],
    buildRequest: () => ({
      body: JSON.stringify({organizationId: "org-forged", type: "Issue", action: "create", data: {id: "iss-forged"}}),
      headers: {
        "content-type": "application/json",
        "linear-signature": crypto.randomBytes(32).toString("hex"),
      },
    }),
  },
  {
    provider: CONNECTOR_SERVICE_JIRA,
    path: `/v1/connectors/${CONNECTOR_SERVICE_JIRA}/events`,
    allowedErrorCodes: [SIGNATURE_INVALID, SIGNATURE_UNCONFIGURED],
    buildRequest: () => ({
      body: JSON.stringify({cloudId: "cloud-forged", webhookEvent: "jira:issue_created", issue: {key: "FORGED-1"}}),
      headers: {
        "content-type": "application/json",
        "x-jira-cloud-id": "cloud-forged",
        "x-hub-signature": `sha256=${crypto.randomBytes(32).toString("hex")}`,
      },
    }),
  },
  {
    provider: CONNECTOR_SERVICE_ZOHO,
    path: `/v1/connectors/${CONNECTOR_SERVICE_ZOHO}/events`,
    allowedErrorCodes: [SIGNATURE_INVALID, SIGNATURE_UNCONFIGURED],
    buildRequest: () => ({
      body: JSON.stringify({orgId: "999999", eventType: "Ticket_Add", payload: {id: "ticket-forged"}}),
      headers: {
        "content-type": "application/json",
        "x-zoho-org-id": "999999",
        "x-zoho-webhook-signature": crypto.randomBytes(32).toString("hex"),
      },
    }),
  },
];

/** Exact hidden turn marker embedded by every outbound connector poster. */
export function turnMarker(turnId: string): string {
  return `<!-- agentsfleet:turn:${turnId} -->`;
}

/** Parses JSON without throwing on non-JSON turn payloads. */
export function parseJsonSafe(raw: string): unknown {
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

/** Finds a fixture's wake entry by `(kind, source)` or fails loudly. */
export function wakeForSource<K extends PrimeFleet["wakes_on"][number]["kind"]>(
  fixture: PrimeFleet, kind: K, source: string,
): Extract<PrimeFleet["wakes_on"][number], {kind: K}> {
  const found = fixture.wakes_on.find(
    (row): row is Extract<PrimeFleet["wakes_on"][number], {kind: K}> =>
      row.kind === kind && "source" in row && row.source === source,
  );
  if (found === undefined) {
    throw new Error(`${fixture.name} wakes on no ${kind} for source ${source}`);
  }
  return found;
}

/** Extracts plain text from a parsed Jira comment body. */
export function extractJiraCommentText(body: z.infer<typeof JiraCommentBodySchema>): string {
  if (typeof body === "string") return body;
  const parts: string[] = [];
  if (body.text !== undefined) parts.push(body.text);
  for (const child of body.content ?? []) parts.push(extractJiraCommentText(child));
  return parts.join("");
}

/** Sorts an optional event list for order-independent set comparisons. */
export function sortedEvents(events: readonly string[] | null | undefined): string[] {
  return [...(events ?? [])].sort();
}
