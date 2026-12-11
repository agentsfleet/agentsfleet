// The live-connectors journey, from a terminal against deployed dev:
// connected GitHub PR wake + connected Slack mention wake and thread reply.
// Reads `tests/fixtures/fleets/live-connectors.json`.

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import { Schema } from "effect";

import { ACCEPTANCE_TARGET_ENV } from "./fixtures/constants.ts";
import { GITHUB_REQUEST_TIMEOUT_MS, callGithub } from "./fixtures/github-rest.ts";
import { accessCards } from "./fixtures/grant-ops.ts";
import { DEPLOYED_DEV_ONLY, connectedWorkspace, onDeployedDev, primeFleetBeside, requireVariables } from "./fixtures/prime-connected.ts";
import { entry, field, primeFleet as primeFixture, wake } from "./fixtures/prime-fleets.ts";
import { isLive, primeSession } from "./fixtures/prime-session.ts";
import { awaitTurn, processed, runWord, turnDetail, turnsOf, type FindTurn, type Turn } from "./fixtures/prime-turns.ts";
import { awaitReply, postMessage } from "./fixtures/slack-web.ts";
import { GATE_STATUS } from "../../src/constants/approvals.ts";

const fixture = primeFixture("live-connectors");
const repository = field(fixture.repository, "repository");
const githubWake = wake(fixture, "app_event");
const slackWake = wake(fixture, "mention");
const githubEvents = field(githubWake.events, "GitHub trigger events");
const SETUP_TIMEOUT_MS = 600_000;
const WAKE_TIMEOUT_MS = 300_000;
const REPLY_TIMEOUT_MS = 120_000;
const SECOND_WAKE_GRACE_MS = 20_000;
const PULL_STEP_TIMEOUT_MS = WAKE_TIMEOUT_MS + SECOND_WAKE_GRACE_MS + 6 * GITHUB_REQUEST_TIMEOUT_MS + 300_000;
const CHANGE_NOTE = `Opened by the ${fixture.name} CLI acceptance journey, which closes it and deletes its branch.`;

const RepositorySchema = Schema.Struct({ default_branch: Schema.String });
const RefSchema = Schema.Struct({ object: Schema.Struct({ sha: Schema.String }) });
const PullSchema = Schema.Struct({ number: Schema.Number, user: Schema.Struct({ login: Schema.String, type: Schema.String }) });
const DigestSchema = Schema.Struct({ action: Schema.String, number: Schema.Number, author: Schema.String, head_ref: Schema.String });
const TriggerPageSchema = Schema.Struct({
  items: Schema.Array(Schema.Struct({
    id: Schema.String, kind: Schema.String, source: Schema.String,
    channel: Schema.NullOr(Schema.String), events: Schema.NullOr(Schema.Array(Schema.String)), repositories: Schema.NullOr(Schema.Array(Schema.String)),
  })),
});

if (!isLive) {
  describe("prime-live-connectors-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else if (!onDeployedDev) {
  describe("prime-live-connectors-live.spec.ts", () => {
    it.skip(DEPLOYED_DEV_ONLY, () => {});
  });
} else {
  describe("live-connectors: GitHub pull request wake and Slack mention thread reply", () => {
    const githubSession = primeSession(connectedWorkspace("github"));
    const slackSession = primeSession(connectedWorkspace("slack"));
    const repoPath = `/repos/${repository}`;
    const slackWord = runWord("connector");
    let githubToken = "";
    let baseBranch = "";
    let githubFleetId = "";
    let slackChannel = "";
    let slackToken = "";
    let slackBot = "";
    let slackFleetId = "";
    let slackFleetName = "";
    const branchOf = new Map<string, string>();

    const learnBranches = async (turns: ReadonlyArray<Turn>): Promise<void> => {
      for (const turn of turns) {
        if (turn.actor !== "github-app" || branchOf.has(turn.turn_id)) continue;
        const detail = await turnDetail(githubSession, githubFleetId, turn.turn_id);
        branchOf.set(turn.turn_id, Schema.decodeUnknownSync(DigestSchema)(JSON.parse(detail.request_json)).head_ref);
      }
    };
    const sentFor = (branch: string): FindTurn => async (turns) => {
      await learnBranches(turns);
      return processed((turn) => branchOf.get(turn.turn_id) === branch)(turns);
    };

    beforeAll(async () => {
      const vars = requireVariables(["ACCEPTANCE_GITHUB_TOKEN", "ACCEPTANCE_SLACK_CHANNEL_ID", "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID"]);
      githubToken = vars.ACCEPTANCE_GITHUB_TOKEN;
      slackChannel = vars.ACCEPTANCE_SLACK_CHANNEL_ID;
      slackToken = vars.ACCEPTANCE_SLACK_USER_TOKEN;
      slackBot = vars.ACCEPTANCE_SLACK_BOT_USER_ID;
      baseBranch = Schema.decodeUnknownSync(RepositorySchema)(await callGithub(githubToken, "GET", repoPath)).default_branch;

      const gh = await primeFleetBeside(githubSession, fixture, `The GitHub repository is ${repository}, and pull requests open against ${baseBranch}.`);
      githubFleetId = gh.fleet_id;
      await awaitTurn(githubSession, githubFleetId, processed((t) => t.turn_id === gh.turn_id), "GitHub setup settles", SETUP_TIMEOUT_MS);

      const sl = await primeFleetBeside(slackSession, fixture, `The Slack channel is ${slackChannel}.`);
      slackFleetId = sl.fleet_id;
      slackFleetName = sl.name;
      await awaitTurn(slackSession, slackFleetId, processed((t) => t.turn_id === sl.turn_id), "Slack setup settles", SETUP_TIMEOUT_MS);
    }, SETUP_TIMEOUT_MS);

    it("subscribes to GitHub with zero pending cards and wakes once on a real pull request", async () => {
      const cards = await accessCards(githubSession, githubFleetId);
      assert.deepEqual(cards.filter((c) => c.status === GATE_STATUS.pending), []);
      const triggers = Schema.decodeUnknownSync(TriggerPageSchema)(await githubSession.json(["fleet", "triggers", "list", githubFleetId])).items;
      const ghTrigger = entry(triggers.filter((r) => r.kind === githubWake.kind && r.source === githubWake.source), 0, "GitHub trigger");
      assert.deepEqual(ghTrigger.repositories, [repository]);
      assert.deepEqual(ghTrigger.events, [...githubEvents]);

      const branch = runWord(`${fixture.name}-`);
      const from = Schema.decodeUnknownSync(RefSchema)(await callGithub(githubToken, "GET", `${repoPath}/git/ref/heads/${baseBranch}`));
      await callGithub(githubToken, "POST", `${repoPath}/git/refs`, { ref: `refs/heads/${branch}`, sha: from.object.sha });
      let prNumber: number | null = null;
      try {
        await callGithub(githubToken, "PUT", `${repoPath}/contents/${branch}.md`, { branch, message: `Add ${branch}.md`, content: Buffer.from(`${CHANGE_NOTE}\n`).toString("base64") });
        const opened = Schema.decodeUnknownSync(PullSchema)(await callGithub(githubToken, "POST", `${repoPath}/pulls`, { head: branch, base: baseBranch, title: `Acceptance: ${branch}`, body: CHANGE_NOTE }));
        prNumber = opened.number;
        const woken = await awaitTurn(githubSession, githubFleetId, sentFor(branch), `GitHub PR ${prNumber} wake`, WAKE_TIMEOUT_MS);
        const detail = await turnDetail(githubSession, githubFleetId, woken.turn_id);
        assert.match(detail.response_text ?? "", new RegExp(`(?<![0-9])${prNumber}(?![0-9])`, "u"));
        await Bun.sleep(SECOND_WAKE_GRACE_MS);
        const turns = await turnsOf(githubSession, githubFleetId);
        await learnBranches(turns);
        assert.deepEqual(turns.filter((t) => branchOf.get(t.turn_id) === branch).map((t) => t.turn_id), [woken.turn_id]);
      } finally {
        try { if (prNumber !== null) await callGithub(githubToken, "PATCH", `${repoPath}/pulls/${prNumber}`, { state: "closed" }); }
        finally { await callGithub(githubToken, "DELETE", `${repoPath}/git/refs/heads/${branch}`); }
      }
    }, PULL_STEP_TIMEOUT_MS);

    it("subscribes to Slack, answers a real mention in thread, and deletes the trigger", async () => {
      const triggers = Schema.decodeUnknownSync(TriggerPageSchema)(await slackSession.json(["fleet", "triggers", "list", slackFleetId])).items
        .filter((r) => r.kind === slackWake.kind && r.source === slackWake.source);
      assert.deepEqual(triggers.map((r) => r.channel), [slackChannel]);
      const posted = await postMessage(slackToken, slackChannel, `<@${slackBot}> ${slackFleetName}: the word is ${slackWord}.`);
      await awaitTurn(slackSession, slackFleetId, processed((t) => t.actor.startsWith("slack:")), "Slack mention turn", WAKE_TIMEOUT_MS);
      const reply = await awaitReply(slackToken, slackChannel, posted.ts, (c) => c.user === slackBot && (c.text ?? "").includes(slackWord), REPLY_TIMEOUT_MS);
      assert.notEqual(reply.ts, posted.ts);
      await slackSession.json(["fleet", "triggers", "delete", slackFleetId, entry(triggers, 0, "Slack trigger").id]);
    }, SETUP_TIMEOUT_MS);
  });
}
