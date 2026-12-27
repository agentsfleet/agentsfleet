// The envoy live-apps journey, from a terminal against deployed dev:
// connected GitHub PR wake + connected Slack mention wake and thread reply.
// Reads `tests/fixtures/fleets/envoy.json`.

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import { Schema } from "effect";

import { ACCEPTANCE_TARGET_ENV } from "../fixtures/constants.ts";
import { GITHUB_REQUEST_TIMEOUT_MS, callGithub } from "../fixtures/github-rest.ts";
import { accessCards, awaitSettledOrResumed } from "../fixtures/access-ops.ts";
import { DEPLOYED_DEV_ONLY, connectedWorkspace, onDeployedDev, primeFleetBeside, requireVariables } from "../fixtures/prime-connected.ts";
import { entry, field, primeFleet as primeFixture, wake } from "../fixtures/prime-fleets.ts";
import { isLive, primeSession } from "../fixtures/prime-session.ts";
import { awaitTurn, processed, runWord, turnDetail, turnsOf, type FindTurn, type Turn } from "../fixtures/prime-turns.ts";
import { awaitReply, postMessage } from "../fixtures/slack-web.ts";
import { GATE_STATUS } from "../../../src/constants/approvals.ts";

const fixture = primeFixture("envoy");
const repository = field(fixture.repository, "repository");
const githubWake = entry(
  fixture.wakes_on.filter((row) => row.kind === "app_event" && row.source === "github"),
  0,
  "GitHub app_event wake",
);
const slackWake = wake(fixture, "mention");
const githubEvents = field(githubWake.events, "GitHub trigger events");
const SETUP_TIMEOUT_MS = 600_000;
const WAKE_TIMEOUT_MS = 300_000;
const REPLY_TIMEOUT_MS = 120_000;
const COMMENT_POLL_MS = 750;
const SECOND_WAKE_GRACE_MS = 12_000;
const PULL_STEP_TIMEOUT_MS = WAKE_TIMEOUT_MS + SECOND_WAKE_GRACE_MS + 6 * GITHUB_REQUEST_TIMEOUT_MS + 300_000;
const CHANGE_NOTE = `Opened by the ${fixture.name} CLI acceptance journey, which closes it and deletes its branch.`;

const RepositorySchema = Schema.Struct({ default_branch: Schema.String });
const RefSchema = Schema.Struct({ object: Schema.Struct({ sha: Schema.String }) });
const PullSchema = Schema.Struct({ number: Schema.Number, user: Schema.Struct({ login: Schema.String, type: Schema.String }) });
const GithubCommentsSchema = Schema.Array(Schema.Struct({ id: Schema.Number, body: Schema.optional(Schema.String) }));
const DigestSchema = Schema.Struct({
  number: Schema.optional(Schema.Number),
  head_ref: Schema.optional(Schema.String),
});
const TriggerPageSchema = Schema.Struct({
  items: Schema.Array(Schema.Struct({
    id: Schema.String,
    kind: Schema.String,
    source: Schema.String,
    channel: Schema.NullOr(Schema.String),
    events: Schema.NullOr(Schema.Array(Schema.String)),
    repositories: Schema.NullOr(Schema.Array(Schema.String)),
  })),
});

if (!isLive) {
  describe("journeys/envoy-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else if (!onDeployedDev) {
  describe("journeys/envoy-live.spec.ts", () => {
    it.skip(DEPLOYED_DEV_ONLY, () => {});
  });
} else {
  describe("envoy: GitHub pull request wake and Slack mention thread reply", () => {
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
    const githubTurns = new Map<string, { readonly headRef: string | undefined; readonly number: number | undefined }>();

    const learnGithubTurns = async (turns: ReadonlyArray<Turn>): Promise<void> => {
      for (const turn of turns) {
        if (turn.actor !== "github-app" || githubTurns.has(turn.turn_id)) continue;
        const detail = await turnDetail(githubSession, githubFleetId, turn.turn_id);
        const parsed = Schema.decodeUnknownOption(DigestSchema)(JSON.parse(detail.request_json));
        githubTurns.set(
          turn.turn_id,
          parsed._tag === "Some"
            ? { headRef: parsed.value.head_ref, number: parsed.value.number }
            : { headRef: undefined, number: undefined },
        );
      }
    };
    const sentFor = (branch: string): FindTurn => async (turns) => {
      await learnGithubTurns(turns);
      return processed((turn) => githubTurns.get(turn.turn_id)?.headRef === branch)(turns);
    };

    async function awaitOutboundGithubComment(prNumber: number, marker: string): Promise<string> {
      const deadline = Date.now() + REPLY_TIMEOUT_MS;
      while (Date.now() < deadline) {
        const comments = Schema.decodeUnknownSync(GithubCommentsSchema)(
          await callGithub(githubToken, "GET", `${repoPath}/issues/${prNumber}/comments`),
        );
        const found = comments.find((row) => (row.body ?? "").includes(marker));
        if (found?.body) return found.body;
        await Bun.sleep(COMMENT_POLL_MS);
      }
      throw new Error(`GitHub PR ${prNumber} received no outbound comment containing ${marker}`);
    }

    async function verifyGithubPullRequest(): Promise<void> {
      const [cards, triggerPage] = await Promise.all([
        accessCards(githubSession, githubFleetId),
        githubSession.json(["fleet", "triggers", "list", githubFleetId]),
      ]);
      assert.deepEqual(cards.filter((c) => c.status === GATE_STATUS.pending), []);
      const triggers = Schema.decodeUnknownSync(TriggerPageSchema)(triggerPage).items;
      const ghTrigger = entry(triggers.filter((r) => r.kind === githubWake.kind && r.source === githubWake.source), 0, "GitHub trigger");
      assert.deepEqual(ghTrigger.repositories, [repository]);
      assert.deepEqual([...(ghTrigger.events ?? [])].sort(), [...githubEvents].sort());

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
        const outboundBody = await awaitOutboundGithubComment(prNumber, `<!-- agentsfleet:turn:${woken.turn_id} -->`);
        assert.match(outboundBody, new RegExp(`(?<![0-9])${prNumber}(?![0-9])`, "u"));
        await Bun.sleep(SECOND_WAKE_GRACE_MS);
        const turns = await turnsOf(githubSession, githubFleetId);
        await learnGithubTurns(turns);
        const matchingTurns = turns.filter((t) => {
          const seen = githubTurns.get(t.turn_id);
          return seen?.headRef === branch || seen?.number === prNumber;
        });
        assert.deepEqual(matchingTurns.map((t) => t.turn_id), [woken.turn_id]);
      } finally {
        try { if (prNumber !== null) await callGithub(githubToken, "PATCH", `${repoPath}/pulls/${prNumber}`, { state: "closed" }); }
        finally { await callGithub(githubToken, "DELETE", `${repoPath}/git/refs/heads/${branch}`); }
      }
    }

    async function verifySlackMention(): Promise<void> {
      const triggers = Schema.decodeUnknownSync(TriggerPageSchema)(await slackSession.json(["fleet", "triggers", "list", slackFleetId])).items
        .filter((r) => r.kind === slackWake.kind && r.source === slackWake.source);
      assert.deepEqual(triggers.map((r) => r.channel), [slackChannel]);
      const posted = await postMessage(slackToken, slackChannel, `<@${slackBot}> ${slackFleetName}: the word is ${slackWord}.`);
      await awaitTurn(slackSession, slackFleetId, processed((t) => t.actor.startsWith("slack:")), "Slack mention turn", WAKE_TIMEOUT_MS);
      const reply = await awaitReply(slackToken, slackChannel, posted.ts, (c) => c.user === slackBot && (c.text ?? "").includes(slackWord), REPLY_TIMEOUT_MS);
      assert.notEqual(reply.ts, posted.ts);
      await slackSession.json(["fleet", "triggers", "delete", slackFleetId, entry(triggers, 0, "Slack trigger").id]);
    }

    beforeAll(async () => {
      const vars = requireVariables(["ACCEPTANCE_GITHUB_TOKEN", "ACCEPTANCE_SLACK_CHANNEL_ID", "ACCEPTANCE_SLACK_USER_TOKEN", "ACCEPTANCE_SLACK_BOT_USER_ID"]);
      githubToken = vars.ACCEPTANCE_GITHUB_TOKEN;
      slackChannel = vars.ACCEPTANCE_SLACK_CHANNEL_ID;
      slackToken = vars.ACCEPTANCE_SLACK_USER_TOKEN;
      slackBot = vars.ACCEPTANCE_SLACK_BOT_USER_ID;

      const [repoResult, slResult] = await Promise.allSettled([
        callGithub(githubToken, "GET", repoPath),
        primeFleetBeside(slackSession, fixture,
          `The Slack channel is ${slackChannel}. Call trigger_add now with kind "mention", source "slack", and channel "${slackChannel}".`),
      ]);
      const setupFailures = [repoResult, slResult]
        .filter((r): r is PromiseRejectedResult => r.status === "rejected")
        .map((r) => r.reason);
      if (setupFailures.length === 1) throw setupFailures[0];
      if (setupFailures.length > 1) throw new AggregateError(setupFailures, "envoy-live setup failed");
      if (repoResult.status !== "fulfilled" || slResult.status !== "fulfilled") {
        throw new Error("unreachable: settled setup results missing");
      }
      baseBranch = Schema.decodeUnknownSync(RepositorySchema)(repoResult.value).default_branch;
      const sl = slResult.value;
      slackFleetId = sl.fleet_id;
      slackFleetName = sl.name;

      const gh = await primeFleetBeside(githubSession, fixture,
        `The GitHub repository is ${repository}, and pull requests open against ${baseBranch}. Call trigger_add now with kind "app_event", source "github", repositories ["${repository}"], and events ["pull_request", "issue_comment"]. GitHub is already connected to this workspace; do not call request_access.`);
      githubFleetId = gh.fleet_id;

      await Promise.all([
        awaitSettledOrResumed(githubSession, githubFleetId, gh.turn_id, "GitHub setup settles", SETUP_TIMEOUT_MS),
        awaitSettledOrResumed(slackSession, slackFleetId, sl.turn_id, "Slack setup settles", SETUP_TIMEOUT_MS),
      ]);
    }, SETUP_TIMEOUT_MS);

    it("subscribes to GitHub and Slack concurrently, answers both real webhooks, and cleans up", async () => {
      const results = await Promise.allSettled([verifyGithubPullRequest(), verifySlackMention()]);
      const failures = results.filter((r): r is PromiseRejectedResult => r.status === "rejected").map((r) => r.reason);
      if (failures.length === 1) throw failures[0];
      if (failures.length > 1) throw new AggregateError(failures, "GitHub and Slack live roundtrips failed");
    }, PULL_STEP_TIMEOUT_MS);
  });
}
