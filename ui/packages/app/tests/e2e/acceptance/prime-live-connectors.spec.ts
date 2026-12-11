/**
 * prime-live-connectors.spec.ts — deployed live GitHub + Slack + connector signature journey.
 *
 * Runs against a deployed stack only: GitHub and Slack deliver live webhooks
 * there and never to localhost. Covers the four proofs of
 * `tests/fixtures/fleets/live-connectors.json`.
 */
import * as crypto from "node:crypto";
import { expect, test } from "@playwright/test";
import { z } from "zod";
import type { TurnDetail } from "@/lib/api/turns";
import { GITHUB_GRANT, TRIGGER_KIND, TriggerSchema } from "@/lib/api/fleet-detail";
import { clientFor } from "./fixtures/api-client";
import { connectedWorkspaceId } from "./fixtures/connected-workspace";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG } from "./fixtures/execution";
import { CONNECTOR_SERVICE_SLACK, listGatesForFleet } from "./fixtures/grants";
import { callGithub, callSlack, requiredVariable, requiredVariables } from "./fixtures/live-services";
import { observed, POLL_INTERVAL_MS, pollFor, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, wake, type PrimedFleet } from "./fixtures/prime-fleets";
import { PRIME_PERSON, settledTurn, threadOf, toolsCalled } from "./fixtures/prime-walk";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.liveConnectors);
const proof = proofs(fixture, 4);
const githubWake = wake(fixture, "app_event");
const slackWake = wake(fixture, "mention");
const STEP_TIMEOUT_MS = 900_000;
const WAKE_TIMEOUT_MS = 300_000;
const REPLY_TIMEOUT_MS = 120_000;
const SECOND_WAKE_GRACE_MS = POLL_INTERVAL_MS * 10;
const SIGNATURE_INVALID = "UZ-WH-010";
const CHANGE_NOTE = `Opened by the ${fixture.name} acceptance journey, which closes it and deletes its branch.`;
const TriggersSchema = z.object({items: z.array(TriggerSchema)});
const RepositorySchema = z.object({default_branch: z.string().min(1)});
const RefSchema = z.object({object: z.object({sha: z.string().min(1)})});
const CommitSchema = z.object({commit: z.object({sha: z.string().min(1)})});
const PullSchema = z.object({number: z.number().int(), user: z.object({login: z.string(), type: z.string()})});
const DigestSchema = z.object({action: z.string(), number: z.number().int(), author: z.string(), head_ref: z.string()});
const PostedSchema = z.object({ts: z.string().min(1)});
const RepliesSchema = z.object({messages: z.array(z.object({ts: z.string(), thread_ts: z.string().optional(), user: z.string().optional(), text: z.string().optional()}))});
const RefusedSchema = z.object({error_code: z.string()});

test.describe.serial(`prime fleet ${fixture.name}`, {tag: POST_DEPLOY_TAG}, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let githubWorkspaceId = "";
  let slackWorkspaceId = "";
  let githubToken = "";
  let baseBranch = "";
  let slackChannel = "";
  let slackToken = "";
  let slackBot = "";
  let githubFleet: PrimedFleet | null = null;
  let slackFleet: PrimedFleet | null = null;
  let postedTs = "";
  const repository = fixture.repository ?? "";
  const repoPath = `/repos/${repository}`;

  const sentForBranch = (branch: string) => (turn: TurnDetail): boolean =>
    turn.actor === "github-app" && DigestSchema.parse(JSON.parse(turn.request_json)).head_ref === branch;

  test.beforeAll(async () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    if (!repository) throw new Error(`${fixture.name}.json names no repository`);
    githubToken = requiredVariable("ACCEPTANCE_GITHUB_TOKEN");
    const slackEnv = requiredVariables(["ACCEPTANCE_SLACK_CHANNEL_ID", "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID"]);
    slackChannel = slackEnv.ACCEPTANCE_SLACK_CHANNEL_ID;
    slackToken = slackEnv.ACCEPTANCE_SLACK_USER_TOKEN;
    slackBot = slackEnv.ACCEPTANCE_SLACK_BOT_USER_ID;

    githubWorkspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: GITHUB_GRANT, provider: "GitHub"});
    slackWorkspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_SLACK, provider: "Slack"});
    baseBranch = (await callGithub(githubToken, "GET", repoPath, RepositorySchema)).default_branch;

    githubFleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, githubWorkspaceId, fixture,
      `${fixture.first_message} The GitHub repository is ${repository}, and pull requests open against ${baseBranch}.`));
    slackFleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, slackWorkspaceId, fixture,
      `${fixture.first_message} The Slack channel is ${slackChannel}.`));
  });

  test.afterAll(async () => {
    if (githubFleet) await purgeFixtureFleet(PRIME_PERSON, githubWorkspaceId, githubFleet.id);
    if (slackFleet) await purgeFixtureFleet(PRIME_PERSON, slackWorkspaceId, slackFleet.id);
    if (postedTs) await callSlack(slackToken, "chat.delete", {channel: slackChannel, ts: postedTs}, z.object({})).catch(() => undefined);
  });

  test(proof(0), async () => {
    if (githubFleet === null) throw new Error("GitHub fleet was not created");
    const gates = await observed(JOURNEY_LEG.observe, () => listGatesForFleet(PRIME_PERSON, githubWorkspaceId, githubFleet!.id));
    expect(gates.filter((gate) => gate.status === "pending")).toEqual([]);
    const triggers = TriggersSchema.parse(
      await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${githubWorkspaceId}/fleets/${githubFleet.id}/triggers`),
    ).items;
    expect(triggers.map((row) => [row.kind, row.source, row.repositories, row.events]))
      .toContainEqual([TRIGGER_KIND.appEvent, githubWake.source, [repository], githubWake.events]);
  });

  test(proof(1), async () => {
    if (githubFleet === null) throw new Error("GitHub fleet was not created");
    const branch = `${fixture.name}-${uniqueTag()}`;
    const from = await callGithub(githubToken, "GET", `${repoPath}/git/ref/heads/${baseBranch}`, RefSchema);
    await callGithub(githubToken, "POST", `${repoPath}/git/refs`, RefSchema, {ref: `refs/heads/${branch}`, sha: from.object.sha});
    let prNumber: number | null = null;
    try {
      await callGithub(githubToken, "PUT", `${repoPath}/contents/${branch}.md`, CommitSchema,
        {branch, message: `Add ${branch}.md`, content: Buffer.from(`${CHANGE_NOTE}\n`).toString("base64")});
      const opened = await callGithub(githubToken, "POST", `${repoPath}/pulls`, PullSchema,
        {head: branch, base: baseBranch, title: `Acceptance: ${branch}`, body: CHANGE_NOTE});
      prNumber = opened.number;
      expect(opened.user.type).toBe("User");
      const woken = await settledTurn(githubWorkspaceId, githubFleet.id, sentForBranch(branch), WAKE_TIMEOUT_MS);
      if (woken === null) throw new Error(`GitHub PR ${prNumber} woke no turn`);
      assertPassed(classifyTerminalTurn(woken));
      expect(woken.response_text).toMatch(new RegExp(`(?<![0-9])${prNumber}(?![0-9])`, "u"));
      await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
      expect((await threadOf(githubWorkspaceId, githubFleet.id)).filter(sentForBranch(branch)).map((t) => t.turn_id)).toEqual([woken.turn_id]);
    } finally {
      try {
        if (prNumber !== null) await callGithub(githubToken, "PATCH", `${repoPath}/pulls/${prNumber}`, PullSchema, {state: "closed"});
      } finally {
        await callGithub(githubToken, "DELETE", `${repoPath}/git/refs/heads/${branch}`, z.null());
      }
    }
  });

  test(proof(2), async () => {
    if (slackFleet === null) throw new Error("Slack fleet was not created");
    const first = entry(fixture, (await threadOf(slackWorkspaceId, slackFleet.id)).filter((t) => t.turn_id === slackFleet?.turnId), 0, "first turn");
    expect(toolsCalled(first)).toContain("trigger_add");
    const triggers = TriggersSchema.parse(
      await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${slackWorkspaceId}/fleets/${slackFleet.id}/triggers`),
    ).items;
    expect(triggers.map((row) => [row.kind, row.source, row.channel])).toContainEqual([TRIGGER_KIND.mention, slackWake.source, slackChannel]);

    const word = uniqueTag();
    const posted = await callSlack(slackToken, "chat.postMessage", {channel: slackChannel, text: `<@${slackBot}> ${slackFleet.name} the word is ${word}`}, PostedSchema);
    postedTs = posted.ts;
    const woken = await settledTurn(slackWorkspaceId, slackFleet.id, (t) => t.actor.startsWith("slack:"), WAKE_TIMEOUT_MS);
    if (woken === null) throw new Error(`Slack mention ${posted.ts} woke no turn`);
    assertPassed(classifyTerminalTurn(woken));
    expect(woken.response_text).toContain(word);
    const reply = await pollFor(async () => {
      const {messages} = await callSlack(slackToken, "conversations.replies", {channel: slackChannel, ts: posted.ts}, RepliesSchema);
      return messages.find((m) => m.ts !== posted.ts && m.user === slackBot) ?? null;
    }, REPLY_TIMEOUT_MS);
    expect(reply?.thread_ts).toBe(posted.ts);
    expect(reply?.text).toContain(word);
  });

  test(proof(3), async () => {
    if (slackFleet === null) throw new Error("Slack fleet was not created");
    const api = requiredVariable("NEXT_PUBLIC_API_URL");
    const forged = JSON.stringify({type: "event_callback", event: {type: "app_mention", channel: slackChannel, text: `<@${slackBot}> ${slackFleet.name}`}});
    const response = await fetch(`${api}/v1/connectors/${CONNECTOR_SERVICE_SLACK}/events`, {
      method: "POST", body: forged, signal: AbortSignal.timeout(30_000),
      headers: {"content-type": "application/json", "x-slack-request-timestamp": String(Math.floor(Date.now() / 1000)),
        "x-slack-signature": `v0=${crypto.randomBytes(32).toString("hex")}`},
    });
    expect(response.status).toBe(401);
    expect(RefusedSchema.parse(await response.json()).error_code).toBe(SIGNATURE_INVALID);
  });
});
