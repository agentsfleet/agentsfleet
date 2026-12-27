/**
 * prime-sam.spec.ts — Sam's deployed live symmetric inbound/outbound connector
 * journey across GitHub, Slack (with interim `message` updates and Pushover
 * `notify` alerts), Linear, Jira, and Zoho Desk.
 *
 * Covers all eight proofs of `tests/fixtures/fleets/sam.json`. GitHub, Slack
 * public mentions (`message` + `notify`), and forged-signature probes carry
 * `@post-deploy`; Slack private/DM, Linear, Jira, and Zoho Desk carry
 * `@live-apps-extended`.
 */
import type { TurnDetail } from "@/lib/api/turns";
import type { PrimedFleet } from "./fixtures/prime-fleets";
import { expect, test } from "@playwright/test";
import { z } from "zod";
import { TRIGGER_KIND } from "@/lib/api/fleet-detail";
import {
  APP_SERVICE_JIRA, APP_SERVICE_LINEAR, APP_SERVICE_PUSHOVER, APP_SERVICE_SLACK, APP_SERVICE_ZOHO, listGatesForFleet,
} from "./fixtures/access";
import { connectedWorkspaceId, workspaceHasConnectedApp } from "./fixtures/connected-workspace";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG } from "./fixtures/execution";
import {
  extractJiraCommentText, FORGED_WEBHOOK_CASES, parseJsonSafe, sortedEvents, turnMarker, wakeForSource,
} from "./fixtures/live-apps";
import {
  callGithub, callJira, callLinear, callSlack, callZoho, DEFAULT_ZOHO_API_BASE, optionalVariable, requiredVariable, requiredVariables,
} from "./fixtures/live-services";
import { observed, pollFor, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs } from "./fixtures/prime-fleets";
import { PRIME_PERSON, settledTurn, succeededTools, threadOf, toolsCalled } from "./fixtures/prime-walk";
import {
  assertSlackThreadRoundtrip, CommitSchema, GithubCommentsSchema, JiraCommentsSchema, JiraCreateSchema, JiraDigestSchema,
  LINEAR_ARCHIVE_MUTATION, LINEAR_COMMENTS_QUERY, LINEAR_CREATE_MUTATION, LinearCommentsSchema, LinearDigestSchema,
  LinearIssueCreateSchema, matchesGithubBranch, matchesGithubPr, PullSchema, readTriggers, RefSchema, RefusedSchema,
  REPLY_TIMEOUT_MS, RepositorySchema, SECOND_WAKE_GRACE_MS, STEP_TIMEOUT_MS, verifySeparatePushoverWorkspace,
  WAKE_TIMEOUT_MS, ZohoCommentsSchema, ZohoCreateSchema, ZohoDigestSchema,
} from "./fixtures/sam-connectors";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.liveConnectors);
const proof = proofs(fixture, 8);
const EXTENDED_CONNECTOR_TAG = "@live-apps-extended";
const githubWake = wakeForSource(fixture, "app_event", "github");
const slackWake = wakeForSource(fixture, "mention", APP_SERVICE_SLACK);
const linearWake = wakeForSource(fixture, "app_event", APP_SERVICE_LINEAR);
const jiraWake = wakeForSource(fixture, "app_event", APP_SERVICE_JIRA);
const zohoWake = wakeForSource(fixture, "app_event", APP_SERVICE_ZOHO);
const CHANGE_NOTE = `Opened by the ${fixture.name} acceptance journey, which closes it and deletes its branch.`;

test.describe(`prime fleet ${fixture.name}`, () => {
  test.setTimeout(STEP_TIMEOUT_MS);

  test.describe.serial("GitHub symmetric inbound and outbound", { tag: POST_DEPLOY_TAG }, () => {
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
      const [ws, repo] = await Promise.all([
        connectedWorkspaceId(PRIME_PERSON, { id: "github", provider: "GitHub" }),
        callGithub(githubToken, "GET", repoPath, RepositorySchema),
      ]);
      workspaceId = ws;
      baseBranch = repo.default_branch;
      fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
        PRIME_PERSON,
        workspaceId,
        fixture,
        `${fixture.first_message} The GitHub repository is ${repository}, and pull requests open against ${baseBranch}. Call trigger_add now with kind "app_event", source "github", repositories ["${repository}"], and events ["pull_request", "issue_comment"].`,
      ));
    });

    test.afterAll(async () => {
      if (fleet !== null) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    });

    test(proof(0), async () => {
      if (fleet === null) throw new Error("GitHub fleet was not created");
      const activeFleet = fleet;
      const [gates, triggers] = await Promise.all([
        observed(JOURNEY_LEG.observe, () => listGatesForFleet(PRIME_PERSON, workspaceId, activeFleet.id)),
        readTriggers(workspaceId, activeFleet.id),
      ]);
      expect(gates.filter((gate) => gate.status === "pending")).toEqual([]);
      expect(triggers.map((row) => [row.kind, row.source, row.repositories, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, githubWake.source, [repository], sortedEvents(githubWake.events)]);
    });

    test(proof(1), async () => {
      if (fleet === null) throw new Error("GitHub fleet was not created");
      const activeFleet = fleet;
      const branch = `${fixture.name}-${uniqueTag()}`;
      const from = await callGithub(githubToken, "GET", `${repoPath}/git/ref/heads/${baseBranch}`, RefSchema);
      await callGithub(githubToken, "POST", `${repoPath}/git/refs`, RefSchema, { ref: `refs/heads/${branch}`, sha: from.object.sha });
      let prNumber: number | null = null;
      try {
        await callGithub(githubToken, "PUT", `${repoPath}/contents/${branch}.md`, CommitSchema, {
          branch, message: `Add ${branch}.md`, content: Buffer.from(`${CHANGE_NOTE}\n`).toString("base64"),
        });
        const opened = await callGithub(githubToken, "POST", `${repoPath}/pulls`, PullSchema, {
          head: branch, base: baseBranch, title: `Acceptance: ${branch}`, body: CHANGE_NOTE,
        });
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
          if (prNumber !== null) await callGithub(githubToken, "PATCH", `${repoPath}/pulls/${prNumber}`, PullSchema, { state: "closed" });
        } finally {
          await callGithub(githubToken, "DELETE", `${repoPath}/git/refs/heads/${branch}`, z.null());
        }
      }
    });
  });

  test(proof(2), { tag: POST_DEPLOY_TAG }, async () => {
    const env = requiredVariables(["ACCEPTANCE_SLACK_CHANNEL_ID", "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID"]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_SLACK, provider: "Slack" });
    const cleanupMessages: { channel: string; ts: string }[] = [];
    let fleetId = "";
    try {
      const [pushoverHere, created] = await Promise.all([
        workspaceHasConnectedApp(PRIME_PERSON, workspaceId, APP_SERVICE_PUSHOVER),
        observed(JOURNEY_LEG.install, () => createPrimeFleet(
          PRIME_PERSON, workspaceId, fixture, `${fixture.first_message} The Slack channel is ${env.ACCEPTANCE_SLACK_CHANNEL_ID}.`,
        )).then((row) => {
          fleetId = row.id;
          return row;
        }),
      ]);
      const first = entry(fixture, (await threadOf(workspaceId, created.id)).filter((t) => t.turn_id === created.turnId), 0, "first turn");
      expect(toolsCalled(first)).toContain("trigger_add");
      const channels = (await readTriggers(workspaceId, created.id))
        .filter((row) => row.kind === TRIGGER_KIND.mention && row.source === slackWake.source).map((row) => row.channel);
      expect(channels).toContain(env.ACCEPTANCE_SLACK_CHANNEL_ID);

      const interimTag = `interim-${uniqueTag()}`;
      const notifyClause = pushoverHere
        ? ` Also call notify once with title "Sam acceptance", message "alert ${interimTag}", and priority "low".`
        : "";
      const woken = await assertSlackThreadRoundtrip(
        workspaceId, created, env.ACCEPTANCE_SLACK_CHANNEL_ID, env.ACCEPTANCE_SLACK_USER_TOKEN, env.ACCEPTANCE_SLACK_BOT_USER_ID,
        true, cleanupMessages,
        `First call message (omitting channel) with text "Working on ${interimTag}".${notifyClause} Then reply with the word.`,
      );
      expect(succeededTools(woken)).toContain("message");
      if (pushoverHere) expect(succeededTools(woken)).toContain("notify");
      else await verifySeparatePushoverWorkspace(fixture);
    } finally {
      for (const msg of cleanupMessages) await callSlack(env.ACCEPTANCE_SLACK_USER_TOKEN, "chat.delete", msg, z.object({})).catch(() => undefined);
      if (fleetId) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
    }
  });

  test(proof(3), { tag: EXTENDED_CONNECTOR_TAG }, async () => {
    const env = requiredVariables([
      "ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID", "ACCEPTANCE_SLACK_DM_CHANNEL_ID",
      "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID",
    ]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_SLACK, provider: "Slack" });
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
      PRIME_PERSON, workspaceId, fixture, `${fixture.first_message} Add a Slack mention trigger for private channel ${env.ACCEPTANCE_SLACK_PRIVATE_CHANNEL_ID}.`,
    ));
    const cleanupMessages: { channel: string; ts: string }[] = [];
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

  test(proof(4), { tag: EXTENDED_CONNECTOR_TAG }, async () => {
    const env = requiredVariables(["ACCEPTANCE_LINEAR_API_KEY", "ACCEPTANCE_LINEAR_TEAM_ID"]);
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_LINEAR, provider: "Linear" });
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
      PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "linear", and events ["Issue", "Comment"], and reply with the issue identifier when woken.`,
    ));
    let issueId: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, linearWake.source, sortedEvents(linearWake.events)]);
      const tag = uniqueTag();
      const created = await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_CREATE_MUTATION,
        { teamId: env.ACCEPTANCE_LINEAR_TEAM_ID, title: `Acceptance ${tag}`, description: `Reply with the ticket key (${tag}).` }, LinearIssueCreateSchema);
      issueId = created.issueCreate.issue.id;
      const matchesIssue = (turn: TurnDetail): boolean =>
        turn.actor === "linear-app" && LinearDigestSchema.safeParse(parseJsonSafe(turn.request_json)).data?.issue_id === issueId;
      const woken = await settledTurn(workspaceId, fleet.id, matchesIssue, WAKE_TIMEOUT_MS);
      if (woken === null) throw new Error(`Linear issue ${created.issueCreate.issue.identifier} woke no turn`);
      assertPassed(classifyTerminalTurn(woken));
      const marker = turnMarker(woken.turn_id);
      const comment = await pollFor(async () => {
        const page = await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_COMMENTS_QUERY, { id: issueId }, LinearCommentsSchema);
        return page.issue.comments.nodes.find((node) => node.body.includes(marker)) ?? null;
      }, REPLY_TIMEOUT_MS);
      expect(comment?.body).toContain(marker);
      await new Promise((resolve) => setTimeout(resolve, SECOND_WAKE_GRACE_MS));
      expect((await threadOf(workspaceId, fleet.id)).filter(matchesIssue).map((t) => t.turn_id)).toEqual([woken.turn_id]);
    } finally {
      if (issueId !== null) await callLinear(env.ACCEPTANCE_LINEAR_API_KEY, LINEAR_ARCHIVE_MUTATION, { id: issueId }, z.unknown()).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(5), { tag: EXTENDED_CONNECTOR_TAG }, async () => {
    const env = requiredVariables(["ACCEPTANCE_JIRA_SITE_URL", "ACCEPTANCE_JIRA_EMAIL", "ACCEPTANCE_JIRA_API_TOKEN", "ACCEPTANCE_JIRA_PROJECT_KEY"]);
    const jira = { siteUrl: env.ACCEPTANCE_JIRA_SITE_URL, email: env.ACCEPTANCE_JIRA_EMAIL, apiToken: env.ACCEPTANCE_JIRA_API_TOKEN };
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_JIRA, provider: "Jira" });
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
      PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "jira", and events ["issue_created", "comment_created"], and reply with the Jira issue key when woken.`,
    ));
    let issueKey: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, jiraWake.source, sortedEvents(jiraWake.events)]);
      const tag = uniqueTag();
      const created = await callJira(jira, "POST", "/issue", JiraCreateSchema, {
        fields: {
          project: { key: env.ACCEPTANCE_JIRA_PROJECT_KEY }, summary: `Acceptance ${tag}`, issuetype: { name: "Task" },
          description: { type: "doc", version: 1, content: [{ type: "paragraph", content: [{ type: "text", text: `Reply with the issue key (${tag}).` }] }] },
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

  test(proof(6), { tag: EXTENDED_CONNECTOR_TAG }, async () => {
    const env = requiredVariables(["ACCEPTANCE_ZOHO_ACCESS_TOKEN", "ACCEPTANCE_ZOHO_ORG_ID", "ACCEPTANCE_ZOHO_DEPARTMENT_ID", "ACCEPTANCE_ZOHO_CONTACT_ID"]);
    const zoho = { apiBase: optionalVariable("ACCEPTANCE_ZOHO_API_BASE", DEFAULT_ZOHO_API_BASE), accessToken: env.ACCEPTANCE_ZOHO_ACCESS_TOKEN, orgId: env.ACCEPTANCE_ZOHO_ORG_ID };
    const workspaceId = await connectedWorkspaceId(PRIME_PERSON, { id: APP_SERVICE_ZOHO, provider: "Zoho Desk" });
    const fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(
      PRIME_PERSON, workspaceId, fixture,
      `${fixture.first_message} Call trigger_add now with kind "app_event", source "zoho", and events ["Ticket_Add", "Ticket_Thread_Add"], and reply with the ticket ID when woken.`,
    ));
    let ticketId: string | null = null;
    try {
      const triggers = await readTriggers(workspaceId, fleet.id);
      expect(triggers.map((row) => [row.kind, row.source, sortedEvents(row.events)]))
        .toContainEqual([TRIGGER_KIND.appEvent, zohoWake.source, sortedEvents(zohoWake.events)]);
      const tag = uniqueTag();
      const created = await callZoho(zoho, "POST", "/tickets", ZohoCreateSchema,
        { subject: `Acceptance ${tag}`, description: `Reply with the ticket ID (${tag}).`, departmentId: env.ACCEPTANCE_ZOHO_DEPARTMENT_ID, contactId: env.ACCEPTANCE_ZOHO_CONTACT_ID });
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
      if (ticketId !== null) await callZoho(zoho, "POST", "/tickets/moveToTrash", z.unknown(), { ticketIds: [ticketId] }).catch(() => undefined);
      await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    }
  });

  test(proof(7), { tag: POST_DEPLOY_TAG }, async () => {
    const api = requiredVariable("NEXT_PUBLIC_API_URL");
    const nowSeconds = Math.floor(Date.now() / 1000);
    await Promise.all(FORGED_WEBHOOK_CASES.map(async (probe) => {
      const req = probe.buildRequest(nowSeconds);
      const response = await fetch(`${api}${probe.path}`, {
        method: "POST", body: req.body, headers: req.headers, signal: AbortSignal.timeout(30_000),
      });
      expect(response.status, `provider=${probe.provider}`).toBe(401);
      expect(probe.allowedErrorCodes, `provider=${probe.provider}`).toContain(RefusedSchema.parse(await response.json()).error_code);
    }));
  });
});
