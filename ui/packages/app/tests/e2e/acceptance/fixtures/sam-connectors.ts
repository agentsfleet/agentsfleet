/**
 * sam-connectors.ts — shared connector roundtrips, schemas, and Pushover
 * capability verification for Sam's deployed live-apps journey.
 */
import type { TurnDetail } from "@/lib/api/turns";
import type { PrimeFleet, PrimedFleet } from "./prime-fleets";
import { expect } from "@playwright/test";
import { z } from "zod";
import { TriggerSchema } from "@/lib/api/fleet-detail";
import { APP_SERVICE_PUSHOVER } from "./access";
import { clientFor } from "./api-client";
import { connectedWorkspaceId } from "./connected-workspace";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG } from "./execution";
import { JiraCommentBodySchema, parseJsonSafe } from "./live-apps";
import { callSlack } from "./live-services";
import { observed, pollFor, uniqueTag } from "./observation";
import { createPrimeFleet, entry } from "./prime-fleets";
import { PRIME_PERSON, settledTurn, succeededTools, threadOf } from "./prime-walk";
import { purgeFixtureFleet } from "./teardown";

const TriggersSchema = z.object({ items: z.array(TriggerSchema) });
const GithubTurnDigestSchema = z.object({ number: z.number().int().optional(), head_ref: z.string().optional() });
const SlackTurnDigestSchema = z.object({ message: z.string() });
const PostedSchema = z.object({ ts: z.string().min(1) });
const SlackMessagesSchema = z.object({
  messages: z.array(z.object({
    ts: z.string(),
    thread_ts: z.string().optional(),
    user: z.string().optional(),
    text: z.string().optional(),
  })),
});

export const STEP_TIMEOUT_MS = 900_000;
export const WAKE_TIMEOUT_MS = 300_000;
export const REPLY_TIMEOUT_MS = 120_000;
export const SECOND_WAKE_GRACE_MS = 12_000;

export const RepositorySchema = z.object({ default_branch: z.string().min(1) });
export const RefSchema = z.object({ object: z.object({ sha: z.string().min(1) }) });
export const CommitSchema = z.object({ commit: z.object({ sha: z.string().min(1) }) });
export const PullSchema = z.object({ number: z.number().int(), user: z.object({ login: z.string(), type: z.string() }) });
export const GithubCommentsSchema = z.array(z.object({ id: z.number().int(), body: z.string().optional() }));
export const LinearIssueCreateSchema = z.object({
  issueCreate: z.object({ success: z.boolean(), issue: z.object({ id: z.string().min(1), identifier: z.string().min(1) }) }),
});
export const LinearCommentsSchema = z.object({
  issue: z.object({ comments: z.object({ nodes: z.array(z.object({ body: z.string() })) }) }),
});
export const LinearDigestSchema = z.object({ issue_id: z.string().min(1) });
export const JiraCreateSchema = z.object({ id: z.string().min(1), key: z.string().min(1) });
export const JiraCommentsSchema = z.object({ comments: z.array(z.object({ body: JiraCommentBodySchema })) });
export const JiraDigestSchema = z.object({ issue_key: z.string().min(1) });
export const ZohoCreateSchema = z.object({ id: z.string().min(1) });
export const ZohoCommentsSchema = z.object({ data: z.array(z.object({ content: z.string().optional() })).optional() }).nullable();
export const ZohoDigestSchema = z.object({ ticket_id: z.string().min(1) });
export const RefusedSchema = z.object({ error_code: z.string() });

export const LINEAR_CREATE_MUTATION =
  "mutation IssueCreate($teamId: String!, $title: String!, $description: String!) { issueCreate(input: { teamId: $teamId, title: $title, description: $description }) { success issue { id identifier } } }";
export const LINEAR_COMMENTS_QUERY =
  "query IssueComments($id: String!) { issue(id: $id) { comments(last: 25) { nodes { body } } } }";
export const LINEAR_ARCHIVE_MUTATION =
  "mutation IssueArchive($id: String!) { issueArchive(id: $id) { success } }";

export async function readTriggers(workspaceId: string, fleetId: string) {
  return TriggersSchema.parse(
    await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${fleetId}/triggers`),
  ).items;
}

export function matchesGithubBranch(branch: string) {
  return (turn: TurnDetail): boolean =>
    turn.actor === "github-app" && GithubTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.head_ref === branch;
}

export function matchesGithubPr(branch: string, prNumber: number) {
  return (turn: TurnDetail): boolean => {
    if (turn.actor !== "github-app") return false;
    const digest = GithubTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data;
    return digest?.head_ref === branch || digest?.number === prNumber;
  };
}

export async function assertSlackThreadRoundtrip(
  workspaceId: string,
  fleet: PrimedFleet,
  channel: string,
  userToken: string,
  botUserId: string,
  mentionBot: boolean,
  cleanup: { channel: string; ts: string }[],
  extraInstruction = "",
): Promise<TurnDetail> {
  const word = uniqueTag();
  const suffix = extraInstruction ? ` ${extraInstruction}` : "";
  const text = mentionBot ? `<@${botUserId}> ${fleet.name} the word is ${word}.${suffix}` : `${fleet.name} dm word is ${word}.${suffix}`;
  const posted = await callSlack(userToken, "chat.postMessage", { channel, text }, PostedSchema);
  cleanup.push({ channel, ts: posted.ts });
  const woken = await settledTurn(workspaceId, fleet.id, matchesSlackWord(word), WAKE_TIMEOUT_MS);
  if (woken === null) throw new Error(`Slack message ${posted.ts} in ${channel} woke no turn`);
  assertPassed(classifyTerminalTurn(woken));
  const reply = await pollFor(async () => {
    const { messages } = await callSlack(userToken, "conversations.replies", { channel, ts: posted.ts }, SlackMessagesSchema);
    return messages.find((m) => m.ts !== posted.ts && m.user === botUserId && (m.text ?? "").includes(word)) ?? null;
  }, REPLY_TIMEOUT_MS);
  expect(reply?.thread_ts).toBe(posted.ts);
  expect(reply?.text).toContain(word);
  return woken;
}

export async function verifySeparatePushoverWorkspace(fixture: PrimeFleet): Promise<void> {
  const pushoverWorkspace = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_PUSHOVER, provider: "Pushover" });
  const tag = uniqueTag();
  const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
    PRIME_PERSON,
    pushoverWorkspace,
    fixture,
    `Call notify once with title "Sam acceptance", message "Acceptance notify ${tag}", and priority "low", then confirm in one line.`,
  ));
  try {
    const turn = entry(fixture, (await threadOf(pushoverWorkspace, fleet.id)).filter((row) => row.turn_id === fleet.turnId), 0, "notify turn");
    assertPassed(classifyTerminalTurn(turn));
    expect(succeededTools(turn)).toContain("notify");
  } finally {
    await purgeFixtureFleet(PRIME_PERSON, pushoverWorkspace, fleet.id);
  }
}

function matchesSlackWord(word: string) {
  return (turn: TurnDetail): boolean =>
    turn.actor.startsWith("slack:") && Boolean(SlackTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.message.includes(word));
}
