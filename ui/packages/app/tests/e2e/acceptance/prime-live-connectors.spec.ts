/**
 * prime-live-connectors.spec.ts — deployed live symmetric inbound/outbound
 * connector journeys across GitHub, Slack, Linear, Jira, and Zoho Desk.
 *
 * Runs against a deployed stack only: providers deliver live webhooks there
 * and never to localhost. Covers all eight proofs of
 * `tests/fixtures/fleets/live-connectors.json` with fail-closed env checks.
 * GitHub, Slack public mentions, and forged-signature probes carry
 * `@post-deploy`; Slack private/DM, Linear, Jira, and Zoho Desk carry
 * `@live-connectors-extended` so deployments are not blocked on extra test keys.
 */
import type { TurnDetail } from "@/lib/api/turns";
import { expect, test } from "@playwright/test";
import { z } from "zod";
import { GITHUB_GRANT, TRIGGER_KIND, TriggerSchema } from "@/lib/api/fleet-detail";
import { clientFor } from "./fixtures/api-client";
import { connectedWorkspaceId } from "./fixtures/connected-workspace";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG } from "./fixtures/execution";
import { CONNECTOR_SERVICE_JIRA, CONNECTOR_SERVICE_LINEAR, CONNECTOR_SERVICE_SLACK, CONNECTOR_SERVICE_ZOHO, listGatesForFleet } from "./fixtures/grants";
import { extractJiraCommentText, FORGED_WEBHOOK_CASES, JiraCommentBodySchema, parseJsonSafe, sortedEvents, turnMarker, wakeForSource } from "./fixtures/live-connectors";
import { callGithub, callJira, callLinear, callSlack, callZoho, DEFAULT_ZOHO_API_BASE, optionalVariable, requiredVariable, requiredVariables } from "./fixtures/live-services";
import { observed, POLL_INTERVAL_MS, pollFor, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, type PrimedFleet } from "./fixtures/prime-fleets";
import { PRIME_PERSON, settledTurn, threadOf, toolsCalled } from "./fixtures/prime-walk";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.liveConnectors);
const proof = proofs(fixture, 8);
const EXTENDED_CONNECTOR_TAG = "@live-connectors-extended";
const githubWake = wakeForSource(fixture, "app_event", "github");
const slackWake = wakeForSource(fixture, "mention", CONNECTOR_SERVICE_SLACK);
const linearWake = wakeForSource(fixture, "app_event", CONNECTOR_SERVICE_LINEAR);
const jiraWake = wakeForSource(fixture, "app_event", CONNECTOR_SERVICE_JIRA);
const zohoWake = wakeForSource(fixture, "app_event", CONNECTOR_SERVICE_ZOHO);
const STEP_TIMEOUT_MS = 900_000;
const WAKE_TIMEOUT_MS = 300_000;
const REPLY_TIMEOUT_MS = 120_000;
const SECOND_WAKE_GRACE_MS = POLL_INTERVAL_MS * 10;
const CHANGE_NOTE = `Opened by the ${fixture.name} acceptance journey, which closes it and deletes its branch.`;

const TriggersSchema = z.object({items: z.array(TriggerSchema)});
const RepositorySchema = z.object({default_branch: z.string().min(1)});
const RefSchema = z.object({object: z.object({sha: z.string().min(1)})});
const CommitSchema = z.object({commit: z.object({sha: z.string().min(1)})});
const PullSchema = z.object({number: z.number().int(), user: z.object({login: z.string(), type: z.string()})});
const GithubCommentsSchema = z.array(z.object({id: z.number().int(), body: z.string().optional()}));
const GithubTurnDigestSchema = z.object({number: z.number().int().optional(), head_ref: z.string().optional()});
const SlackTurnDigestSchema = z.object({message: z.string()});
const PostedSchema = z.object({ts: z.string().min(1)});
const SlackMessagesSchema = z.object({messages: z.array(z.object({ts: z.string(), thread_ts: z.string().optional(), user: z.string().optional(), text: z.string().optional()}))});
const LinearIssueCreateSchema = z.object({issueCreate: z.object({success: z.boolean(), issue: z.object({id: z.string().min(1), identifier: z.string().min(1)})})});
const LinearCommentsSchema = z.object({issue: z.object({comments: z.object({nodes: z.array(z.object({body: z.string()}))})})});
const LinearDigestSchema = z.object({issue_id: z.string().min(1)});
const JiraCreateSchema = z.object({id: z.string().min(1), key: z.string().min(1)});
const JiraCommentsSchema = z.object({comments: z.array(z.object({body: JiraCommentBodySchema}))});
const JiraDigestSchema = z.object({issue_key: z.string().min(1)});
const ZohoCreateSchema = z.object({id: z.string().min(1)});
const ZohoCommentsSchema = z.object({data: z.array(z.object({content: z.string().optional()})).optional()}).nullable();
const ZohoDigestSchema = z.object({ticket_id: z.string().min(1)});
const RefusedSchema = z.object({error_code: z.string()});

const LINEAR_CREATE_MUTATION = "mutation IssueCreate($teamId: String!, $title: String!, $description: String!) { issueCreate(input: { teamId: $teamId, title: $title, description: $description }) { success issue { id identifier } } }";
const LINEAR_COMMENTS_QUERY = "query IssueComments($id: String!) { issue(id: $id) { comments(last: 25) { nodes { body } } } }";
const LINEAR_ARCHIVE_MUTATION = "mutation IssueArchive($id: String!) { issueArchive(id: $id) { success } }";

test.describe(`prime fleet ${fixture.name}`, () => {
  test.setTimeout(STEP_TIMEOUT_MS);

  test.describe.serial("GitHub symmetric inbound and outbound", {tag: POST_DEPLOY_TAG}, () => {
    let workspaceId = "";
    let githubToken = "";
    let baseBranch = "";
    let fleet: PrimedFleet | null = null;
    const repository = fixture.repository ?? "";
    const repoPath = `/repos/${repository}`;

    test.beforeAll(async () => {
      test.setTimeout(STEP_TIMEOUT_MS);
      if (!repository) throw new Error(`${fixture.name}.json names no repository`);
      githubToken = requiredVariable("ACCEPTANCE_GITHUB_TOKEN");
      workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: GITHUB_GRANT, provider: "GitHub"});
      baseBranch = (await callGithub(githubToken, "GET", repoPath, RepositorySchema)).default_branch;
      fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
        `${fixture.first_message} The GitHub repository is ${repository}, and pull requests open against ${baseBranch}. Call trigger_add now with kind "app_event", source "github", repositories ["${repository}"], and events ["pull_request", "issue_comment"], and call request_access for GitHub read access on ${repository}.`));
    });

    test.afterAll(async () => {
      if (fleet) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    });

    test(proof(0), async () => {
      if (fleet === null) throw new Error("GitHub fleet was not created");
      const activeFleet = fleet;
      const gates = await observed(JOURNEY_LEG.observe, () => listGatesForFleet(PRIME_PERSON, workspaceId, activeFleet.id));
      expect(gates.filter((gate) => gate.status === "pending")).toEqual([]);
      const triggers = await readTriggers(workspaceId, activeFleet.id);
      expect(triggers.map((row) => [row.kind, row.source, row.repositories, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, githubWake.source, [repository], sortedEvents(githubWake.events)]);
    });

    test(proof(1), async () => {
      if (fleet === null) throw new Error("GitHub fleet was not created");
      const activeFleet = fleet;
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
        const woken = await settledTurn(workspaceId, activeFleet.id, matchesGithubBranch(branch), WAKE_TIMEOUT_MS);
        if (woken === null) throw new Error(`GitHub PR ${prNumber} woke no turn`);
        assertPassed(classifyTerminalTurn(woken));
        expect(woken.response_text).toMatch(new RegExp(`(?<![0-9])${prNumber}(?![0-9])`, "u"));
        const marker = turnMarker(woken.turn_id);
        const comment = await pollFor(async () => {
          const comments = await callGithub(githubToken, "GET", `${repoPath}/issues/${prNumber}/comments`, GithubCommentsSchema);
          return comments.find((row) => (row.body ?? "").includes(marker)) ?? null;
        }, REPLY_TIMEOUT_MS);
        expect(comment?.body).toContain(marker);
        expect(comment?.body).toMatch(new RegExp(`(?<![0-9])${prNumber}(?![0-9])`, "u"));
        await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
        const turnsForPr = (await threadOf(workspaceId, activeFleet.id)).filter(matchesGithubPr(branch, prNumber));
        expect(turnsForPr.map((t) => t.turn_id)).toEqual([woken.turn_id]);
      } finally {
        try {
          if (prNumber !== null) await callGithub(githubToken, "PATCH", `${repoPath}/pulls/${prNumber}`, PullSchema, {state: "closed"});
        } finally {
          await callGithub(githubToken, "DELETE", `${repoPath}/git/refs/heads/${branch}`, z.null());
        }
      }
    });
  });

  test(proof(2), {tag: POST_DEPLOY_TAG}, async () => {
    const env = requiredVariables(["ACCEPTANCE_SLACK_CHANNEL_ID", "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID"]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_SLACK, provider: "Slack"});
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} The Slack channel is ${env.ACCEPTANCE_SLACK_CHANNEL_ID}.`));
    const cleanupMessages: {channel: string; ts: string}[] = [];
    try {
      const first = entry(fixture, (await threadOf(workspaceId, fleet.id)).filter((t) => t.turn_id === fleet.turnId), 0, "first turn");
      expect(toolsCalled(first)).toContain("trigger_add");
      const channels = (await readTriggers(workspaceId, fleet.id))
        .filter((row) => row.kind === TRIGGER_KIND.mention && row.source === slackWake.source).map((row) => row.channel);
      expect(channels).toContain(env.ACCEPTANCE_SLACK_CHANNEL_ID);
      await assertSlackThreadRoundtrip(workspaceId, fleet, env.ACCEPTANCE_SLACK_CHANNEL_ID, env.ACCEPTANCE_SLACK_USER_TOKEN, env.ACCEPTANCE_SLACK_BOT_USER_ID, true, cleanupMessages);
    } finally {
      for (const msg of cleanupMessages) await callSlack(env.ACCEPTANCE_SLACK_USER_TOKEN, "chat.delete", msg, z.object({})).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(3), {tag: EXTENDED_CONNECTOR_TAG}, async () => {
    const env = requiredVariables([
      "ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID", "ACCEPTANCE_SLACK_DM_CHANNEL_ID",
      "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID",
    ]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_SLACK, provider: "Slack"});
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Add a Slack mention trigger for private channel ${env.ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID}.`));
    const cleanupMessages: {channel: string; ts: string}[] = [];
    try {
      const channels = (await readTriggers(workspaceId, fleet.id))
        .filter((row) => row.kind === TRIGGER_KIND.mention && row.source === slackWake.source).map((row) => row.channel);
      expect(channels).toContain(env.ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID);
      await assertSlackThreadRoundtrip(workspaceId, fleet, env.ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID, env.ACCEPTANCE_SLACK_USER_TOKEN, env.ACCEPTANCE_SLACK_BOT_USER_ID, true, cleanupMessages);
      await assertSlackThreadRoundtrip(workspaceId, fleet, env.ACCEPTANCE_SLACK_DM_CHANNEL_ID, env.ACCEPTANCE_SLACK_USER_TOKEN, env.ACCEPTANCE_SLACK_BOT_USER_ID, false, cleanupMessages);
    } finally {
      for (const msg of cleanupMessages) await callSlack(env.ACCEPTANCE_SLACK_USER_TOKEN, "chat.delete", msg, z.object({})).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(4), {tag: EXTENDED_CONNECTOR_TAG}, async () => {
    const env = requiredVariables(["ACCEPTANCE_LINEAR_API_KEY", "ACCEPTANCE_LINEAR_TEAM_ID"]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_LINEAR, provider: "Linear"});
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "linear", and events ["Issue", "Comment"], and reply with the issue identifier when woken.`));
    let issueId: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, linearWake.source, sortedEvents(linearWake.events)]);
      const tag = uniqueTag();
      const created = await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_CREATE_MUTATION,
        {teamId: env.ACCEPTANCE_LINEAR_TEAM_ID, title: `Acceptance ${tag}`, description: `Reply with the ticket key (${tag}).`}, LinearIssueCreateSchema);
      issueId = created.issueCreate.issue.id;
      const matchesIssue = (turn: TurnDetail): boolean =>
        turn.actor === "linear-app" && LinearDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.issue_id === issueId;
      const woken = await settledTurn(workspaceId, fleet.id, matchesIssue, WAKE_TIMEOUT_MS);
      if (woken === null) throw new Error(`Linear issue ${created.issueCreate.issue.identifier} woke no turn`);
      assertPassed(classifyTerminalTurn(woken));
      const marker = turnMarker(woken.turn_id);
      const comment = await pollFor(async () => {
        const page = await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_COMMENTS_QUERY, {id: issueId}, LinearCommentsSchema);
        return page.issue.comments.nodes.find((node) => node.body.includes(marker)) ?? null;
      }, REPLY_TIMEOUT_MS);
      expect(comment?.body).toContain(marker);
      await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
      expect((await threadOf(workspaceId, fleet.id)).filter(matchesIssue).map((t) => t.turn_id)).toEqual([woken.turn_id]);
    } finally {
      if (issueId !== null) await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_ARCHIVE_MUTATION, {id: issueId}, z.unknown()).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(5), {tag: EXTENDED_CONNECTOR_TAG}, async () => {
    const env = requiredVariables(["ACCEPTANCE_JIRA_SITE_URL", "ACCEPTANCE_JIRA_EMAIL", "ACCEPTANCE_JIRA_API_TOKEN", "ACCEPTANCE_JIRA_PROJECT_KEY"]);
    const jira = {siteUrl: env.ACCEPTANCE_JIRA_SITE_URL, email: env.ACCEPTANCE_JIRA_EMAIL, apiToken: env.ACCEPTANCE_JIRA_API_TOKEN};
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_JIRA, provider: "Jira"});
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "jira", and events ["issue_created", "comment_created"], and reply with the Jira issue key when woken.`));
    let issueKey: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, jiraWake.source, sortedEvents(jiraWake.events)]);
      const tag = uniqueTag();
      const created = await callJira(jira, "POST", "/issue", JiraCreateSchema, {
        fields: {
          project: {key: env.ACCEPTANCE_JIRA_PROJECT_KEY}, summary: `Acceptance ${tag}`, issuetype: {name: "Task"},
          description: {type: "doc", version: 1, content: [{type: "paragraph", content: [{type: "text", text: `Reply with the issue key (${tag}).`}]}]},
        },
      });
      issueKey = created.key;
      const matchesIssue = (turn: TurnDetail): boolean =>
        turn.actor === "jira-app" && JiraDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.issue_key === issueKey;
      const woken = await settledTurn(workspaceId, fleet.id, matchesIssue, WAKE_TIMEOUT_MS);
      if (woken === null) throw new Error(`Jira issue ${issueKey} woke no turn`);
      assertPassed(classifyTerminalTurn(woken));
      const marker = turnMarker(woken.turn_id);
      const comment = await pollFor(async () => {
        const page = await callJira(jira, "GET", `/issue/${issueKey}/comment`, JiraCommentsSchema);
        return page.comments.find((entryRow) => extractJiraCommentText(entryRow.body).includes(marker)) ?? null;
      }, REPLY_TIMEOUT_MS);
      expect(comment).not.toBeNull();
      await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
      expect((await threadOf(workspaceId, fleet.id)).filter(matchesIssue).map((t) => t.turn_id)).toEqual([woken.turn_id]);
    } finally {
      if (issueKey !== null) await callJira(jira, "DELETE", `/issue/${issueKey}`, z.null()).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(6), {tag: EXTENDED_CONNECTOR_TAG}, async () => {
    const env = requiredVariables(["ACCEPTANCE_ZOHO_ACCESS_TOKEN", "ACCEPTANCE_ZOHO_ORG_ID", "ACCEPTANCE_ZOHO_DEPARTMENT_ID", "ACCEPTANCE_ZOHO_CONTACT_ID"]);
    const zoho = {apiBase: optionalVariable("ACCEPTANCE_ZOHO_API_BASE", DEFAULT_ZOHO_API_BASE), accessToken: env.ACCEPTANCE_ZOHO_ACCESS_TOKEN, orgId: env.ACCEPTANCE_ZOHO_ORG_ID};
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, {id: CONNECTOR_SERVICE_ZOHO, provider: "Zoho Desk"});
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "zoho", and events ["Ticket_Add", "Ticket_Thread_Add"], and reply with the ticket ID when woken.`));
    let ticketId: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, zohoWake.source, sortedEvents(zohoWake.events)]);
      const tag = uniqueTag();
      const created = await callZoho(zoho, "POST", "/tickets", ZohoCreateSchema,
        {subject: `Acceptance ${tag}`, description: `Reply with the ticket ID (${tag}).`, departmentId: env.ACCEPTANCE_ZOHO_DEPARTMENT_ID, contactId: env.ACCEPTANCE_ZOHO_CONTACT_ID});
      ticketId = created.id;
      const matchesTicket = (turn: TurnDetail): boolean =>
        turn.actor === "zoho-app" && ZohoDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.ticket_id === ticketId;
      const woken = await settledTurn(workspaceId, fleet.id, matchesTicket, WAKE_TIMEOUT_MS);
      if (woken === null) throw new Error(`Zoho ticket ${ticketId} woke no turn`);
      assertPassed(classifyTerminalTurn(woken));
      const marker = turnMarker(woken.turn_id);
      const comment = await pollFor(async () => {
        const page = await callZoho(zoho, "GET", `/tickets/${ticketId}/comments?limit=25`, ZohoCommentsSchema);
        return page?.data?.find((row) => (row.content ?? "").includes(marker)) ?? null;
      }, REPLY_TIMEOUT_MS);
      expect(comment?.content).toContain(marker);
      await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
      expect((await threadOf(workspaceId, fleet.id)).filter(matchesTicket).map((t) => t.turn_id)).toEqual([woken.turn_id]);
    } finally {
      if (ticketId !== null) await callZoho(zoho, "POST", "/tickets/moveToTrash", z.unknown(), {ticketIds: [ticketId]}).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(7), {tag: POST_DEPLOY_TAG}, async () => {
    const api = requiredVariable("NEXT_PUBLIC_API_URL");
    const nowSeconds = Math.floor(Date.now() / 1000);
    for (const probe of FORGED_WEBHOOK_CASES) {
      const req = probe.buildRequest(nowSeconds);
      const response = await fetch(`${api}${probe.path}`, {
        method: "POST", body: req.body, headers: req.headers, signal: AbortSignal.timeout(30_000),
      });
      expect(response.status, `provider=${probe.provider}`).toBe(401);
      expect(probe.allowedErrorCodes, `provider=${probe.provider}`).toContain(RefusedSchema.parse(await response.json()).error_code);
    }
  });
});

async function readTriggers(workspaceId: string, fleetId: string) {
  return TriggersSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${fleetId}/triggers`)).items;
}

function matchesGithubBranch(branch: string) {
  return (turn: TurnDetail): boolean =>
    turn.actor === "github-app" && GithubTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.head_ref === branch;
}

function matchesGithubPr(branch: string, prNumber: number) {
  return (turn: TurnDetail): boolean => {
    if (turn.actor !== "github-app") return false;
    const digest = GithubTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data;
    return digest?.head_ref === branch || digest?.number === prNumber;
  };
}

function matchesSlackWord(word: string) {
  return (turn: TurnDetail): boolean =>
    turn.actor.startsWith("slack:") && Boolean(SlackTurnDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.message.includes(word));
}

async function assertSlackThreadRoundtrip(
  workspaceId: string, fleet: PrimedFleet, channel: string, userToken: string, botUserId: string,
  mentionBot: boolean, cleanup: {channel: string; ts: string}[],
) {
  const word = uniqueTag();
  const text = mentionBot ? `<@${botUserId}> ${fleet.name} the word is ${word}` : `${fleet.name} dm word is ${word}`;
  const posted = await callSlack(userToken, "chat.postMessage", {channel, text}, PostedSchema);
  cleanup.push({channel, ts: posted.ts});
  const woken = await settledTurn(workspaceId, fleet.id, matchesSlackWord(word), WAKE_TIMEOUT_MS);
  if (woken === null) throw new Error(`Slack message ${posted.ts} in ${channel} woke no turn`);
  assertPassed(classifyTerminalTurn(woken));
  const reply = await pollFor(async () => {
    const {messages} = await callSlack(userToken, "conversations.replies", {channel, ts: posted.ts}, SlackMessagesSchema);
    return messages.find((m) => m.ts !== posted.ts && m.user === botUserId && (m.text ?? "").includes(word)) ?? null;
  }, REPLY_TIMEOUT_MS);
  expect(reply?.thread_ts).toBe(posted.ts);
  expect(reply?.text).toContain(word);
}
