/**
 * journeys/dispatcher.spec.ts — Dispatcher's release operations coordinator journey covering
 * `schedule` timers & exact-timing background crons, signed webhooks with
 * `trigger_add`/`trigger_list`/`trigger_remove`, cross-fleet steering of Scout
 * via `fleet_steer`/`fleet_activity`, and durable task lifecycle controls
 * (`task_start`, `task_input`, `task_control`) with plain-chat isolation.
 *
 * Covers all five proofs of `tests/fixtures/fleets/dispatcher.json` and exercises 9
 * live runner tools.
 */
import type { BrowserContext, Page } from "@playwright/test";
import type { Schedule } from "@/lib/api/schedule-types";
import type { PrimedFleet } from "../fixtures/prime-fleets";
import * as crypto from "node:crypto";
import { expect, test } from "@playwright/test";
import { TRIGGER_KIND } from "@/lib/api/fleet-detail";
import { SchedulePageSchema } from "@/lib/api/schedule-types";
import { DURABLE_TASK_STATUS } from "@/lib/api/tasks";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { TASK_REPORT_PREFIX } from "@/lib/turns/turn-payload";
import { clientFor } from "../fixtures/api-client";
import { fixtureSubject, signedInContext } from "../fixtures/auth";
import { POST_DEPLOY_TAG } from "../fixtures/constants";
import {
  assertPassed,
  classifyTerminalTurn,
  failWith,
  JOURNEY_LEG,
  turnHasSettled,
  VERDICT_KIND,
} from "../fixtures/execution";
import {
  AcceptedSchema,
  CallRecordSchema,
  CreatedScheduleSchema,
  FINISHED_TASK_STATES,
  goalChecks,
  postWebhook,
  RefusedSchema,
  SIGNATURE_INVALID,
  signWebhook,
  StartedSchema,
  SteerBodySchema,
  TaskSchema,
  TasksSchema,
  TriggersSchema,
  VERIFIER,
} from "../fixtures/dispatcher-ops";
import { workspaceHref } from "../fixtures/nav";
import { observed, POLL_INTERVAL_MS, pollFor, uniqueTag } from "../fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, wake } from "../fixtures/prime-fleets";
import { callTo, messageOf, PRIME_PERSON, say, settledTurn, succeededTools, threadOf, toolsCalled } from "../fixtures/prime-walk";
import { probeMessage, probeReply, tokenMessage } from "../fixtures/probe";
import { getDefaultWorkspaceId } from "../fixtures/seed";
import { purgeFixtureFleet } from "../fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.releaseScout);
const peer = primeFleet(PRIME_FLEET.researchChat);
const proof = proofs(fixture, 5);
const schedule = wake(fixture, "schedule");
const webhook = wake(fixture, "webhook");
const taskRequest = entry(fixture, fixture.follow_ups, 3, "durable task follow-up");
const STEP_TIMEOUT_MS = 900_000;
const RENDER_TIMEOUT_MS = 15_000;
const SYNC_TIMEOUT_MS = 60_000;
const RUN_TIMEOUT_MS = 240_000;
const TASK_TIMEOUT_MS = 720_000;

test.describe.serial(`prime fleet ${fixture.name}`, { tag: POST_DEPLOY_TAG }, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let context: BrowserContext | null = null;
  let sharedPage: Page | null = null;
  let fleet: PrimedFleet | null = null;
  let directed: PrimedFleet | null = null;
  const webhookSecret = crypto.randomBytes(24).toString("hex");
  const peerWord = uniqueTag();

  const activePage = (): Page => {
    if (sharedPage === null) throw new Error("shared browser session was not initialized");
    return sharedPage;
  };
  const primed = (): PrimedFleet => {
    if (fleet === null) throw new Error(`${fixture.name} was not created`);
    return fleet;
  };
  const fleetPath = () => `/v1/workspaces/${workspaceId}/fleets/${primed().id}`;
  const schedules = async (): Promise<Schedule[]> =>
    SchedulePageSchema.parse(await observed(JOURNEY_LEG.observe, () => clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/schedules`))).items;
  const tasks = async () =>
    TasksSchema.parse(await observed(JOURNEY_LEG.observe, () => clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/durable_tasks`))).items;
  const taskDetail = async (taskId: string) =>
    TaskSchema.parse(await observed(JOURNEY_LEG.observe, () => clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/durable_tasks/${taskId}`))).context;
  const callArguments = async (turnId: string, callId: string) =>
    CallRecordSchema.parse(await observed(JOURNEY_LEG.observe, () =>
      clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/turns/${turnId}/items/${encodeURIComponent(callId)}`))).arguments;

  async function verifyTaskLifecycleControl(page: Page, startedTaskId: string): Promise<void> {
    const holdStart = await say(page, workspaceId, primed().id,
      `Call task_start once with target api_only, title "Hold window check", objective "Wait for explicit operator release via task_input; before receiving it, call run_command with command_line 'sleep 120' and wait_ms_before_async 60000.", and one completion check that passes only after operator release text arrives. Reply "Hold task started." and end this turn.`);
    assertPassed(classifyTerminalTurn(holdStart));
    const holdTask = (await tasks()).find((row) => row.id !== startedTaskId);
    if (!holdTask) throw new Error("hold task did not appear in active durable_tasks");
    const holdTaskId = holdTask.id;
    const controlled = await say(page, workspaceId, primed().id,
      `Manage durable task ${holdTaskId} in order: 1) call task_control with durable_task_id "${holdTaskId}" and action "pause"; 2) call task_input with durable_task_id "${holdTaskId}" and text "Hold release until operator confirms."; 3) call task_control with durable_task_id "${holdTaskId}" and action "cancel". Confirm in one line.`);
    assertPassed(classifyTerminalTurn(controlled));
    expect(succeededTools(controlled)).toEqual(expect.arrayContaining(["task_control", "task_input"]));
    expect((await taskDetail(holdTaskId)).state).toBe(DURABLE_TASK_STATUS.cancelled);
    const settled = await pollFor(
      async () => ((await threadOf(workspaceId, primed().id)).every((t) => turnHasSettled(t.status)) ? true : null),
      SYNC_TIMEOUT_MS,
    );
    expect(settled).toBe(true);
  }

  test.beforeAll(async ({ browser }) => {
    test.setTimeout(STEP_TIMEOUT_MS);
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    const results = await Promise.allSettled([
      clientFor(PRIME_PERSON).post(`/v1/workspaces/${workspaceId}/secrets`, {
        name: webhook.secret_name, kind: "webhook_secret", data: { webhook_secret: webhookSecret },
      }),
      observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture)).then((c) => { fleet = c; }),
      observed(JOURNEY_LEG.install, () => createPrimeFleet(
        PRIME_PERSON, workspaceId, peer,
        `${peer.first_message} Today's word is ${peerWord}. When asked for today's word, state ${peerWord} directly in your reply text.`,
      )).then((c) => { directed = c; }),
    ]);
    const failures = results.filter((r): r is PromiseRejectedResult => r.status === "rejected").map((r) => r.reason);
    if (failures.length === 1) throw failures[0];
    if (failures.length > 1) throw new AggregateError(failures, "dispatcher setup failed");
    const opened = await signedInContext(browser, PRIME_PERSON);
    context = opened.context;
    sharedPage = opened.page;
    await sharedPage.goto(workspaceHref(workspaceId, `fleets/${primed().id}`));
  });

  test.afterAll(async () => {
    try {
      try {
        for (const item of [fleet, directed]) if (item !== null) await purgeFixtureFleet(PRIME_PERSON, workspaceId, item.id);
      } finally {
        if (workspaceId) {
          await clientFor(PRIME_PERSON).delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(webhook.secret_name)}`).catch(() => undefined);
        }
      }
    } finally {
      if (context !== null) await context.close();
    }
  });

  test(proof(0), async () => {
    const page = activePage();
    const token = uniqueTag();
    const wakeMessage = tokenMessage(entry(fixture, fixture.remembers, 0, "memory"), token);
    const asked = await say(
      page,
      workspaceId,
      primed().id,
      `Exercise the schedule tool in order: ` +
        `1) call schedule with {"action":"create","duration_seconds":300,"prompt":"throwaway","yield_turn":false}; ` +
        `2) call schedule with {"action":"list"}; ` +
        `3) call schedule with {"action":"cancel","timer_id":"<the throwaway timer id>"}; ` +
        `4) call schedule with {"action":"create","duration_seconds":5,"prompt":${JSON.stringify(wakeMessage)}}.`,
    );
    expect(["processed", "sleeping"]).toContain(asked.status);
    expect(succeededTools(asked)).toContain("schedule");
    const fired = await settledTurn(
      workspaceId,
      primed().id,
      (turn) => turn.actor.startsWith("timer:") && messageOf(turn) === wakeMessage,
      120_000,
    );
    if (fired === null) failWith({ kind: VERDICT_KIND.environment, leg: JOURNEY_LEG.run, detail: "one-shot fleet timer did not fire" });
    assertPassed(classifyTerminalTurn(fired));
    expect(fired.response_text).toContain(probeReply(token));
  });

  test(proof(1), async () => {
    const page = activePage();
    const asked = await say(
      page,
      workspaceId,
      primed().id,
      `${entry(fixture, fixture.follow_ups, 1, "webhook follow-up")} Call trigger_add once with kind "webhook", source "${webhook.source}", secret_name "${webhook.secret_name}" and verifier ${JSON.stringify(VERIFIER)}.`,
    );
    assertPassed(classifyTerminalTurn(asked));
    const triggers = TriggersSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/triggers`)).items;
    expect(triggers.map((row) => [row.kind, row.source])).toEqual([[TRIGGER_KIND.webhook, webhook.source]]);
    const trigger = entry(fixture, triggers, 0, "webhook trigger");
    if (!trigger.url) throw new Error("webhook trigger returned no URL");

    const body = JSON.stringify({ sender: webhook.source, delivery: uniqueTag() });
    const first = await postWebhook(trigger.url, body, signWebhook(webhookSecret, body));
    expect(first.status).toBe(202);
    const accepted = AcceptedSchema.parse(first.answer);
    expect(accepted.replayed).toBe(false);
    const woken = await settledTurn(workspaceId, primed().id, (turn) => turn.turn_id === accepted.turn_id, RUN_TIMEOUT_MS);
    if (woken === null) throw new Error(`delivery ${accepted.turn_id} never settled`);
    assertPassed(classifyTerminalTurn(woken));

    const replay = await postWebhook(trigger.url, body, signWebhook(webhookSecret, body));
    expect(replay.status).toBe(202);
    expect(AcceptedSchema.parse(replay.answer)).toEqual({ turn_id: accepted.turn_id, replayed: true });
    const forgedBody = JSON.stringify({ sender: webhook.source, delivery: uniqueTag() });
    const refused = await postWebhook(trigger.url, forgedBody, signWebhook(crypto.randomBytes(24).toString("hex"), forgedBody));
    expect(refused.status).toBe(401);
    expect(RefusedSchema.parse(refused.answer).error_code).toBe(SIGNATURE_INVALID);
    await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL_MS * 3));
    const webhookTurns = (await threadOf(workspaceId, primed().id)).filter((turn) => turn.event_type === "webhook");
    expect(webhookTurns.map((turn) => turn.turn_id)).toEqual([accepted.turn_id]);

    const cleaned = await say(
      page,
      workspaceId,
      primed().id,
      `Call trigger_list once, then call trigger_remove with trigger_id "${trigger.id}", and confirm briefly.`,
    );
    assertPassed(classifyTerminalTurn(cleaned));
    expect(succeededTools(cleaned)).toEqual(expect.arrayContaining(["trigger_list", "trigger_remove"]));
    expect(TriggersSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/triggers`)).items).toEqual([]);
  });

  test(proof(2), async () => {
    if (directed === null) throw new Error(`peer fleet ${peer.name} was not created`);
    const page = activePage();
    expect(entry(fixture, fixture.steers, 0, "steered fleet")).toBe(peer.name);
    const asked = await say(
      page,
      workspaceId,
      primed().id,
      `${entry(fixture, fixture.follow_ups, 2, "fleet steer follow-up")} The fleet named ${directed.name} has fleet_id ${directed.id}. After fleet_steer, read fleet_activity until she answers and include her word in your reply. Do not call schedule, sleep, or set a timer.`,
    );
    assertPassed(classifyTerminalTurn(asked));
    expect(callTo(asked, "fleet_steer")).toMatchObject({ fleet_id: directed.id });
    expect(succeededTools(asked)).toContain("fleet_activity");
    const steered = await settledTurn(
      workspaceId,
      directed.id,
      (turn) => turn.actor === `fleet:${primed().id}` && SteerBodySchema.parse(JSON.parse(turn.request_json)).sender_turn_id === asked.turn_id,
      RUN_TIMEOUT_MS,
    );
    if (steered === null) throw new Error(`peer fleet received no turn from ${fixture.name}`);
    assertPassed(classifyTerminalTurn(steered));
    const steeredBack = (steered.tool_calls?.calls ?? []).some(
      (call) => call.name === "fleet_steer" && call.status === TOOL_CALL_STATUS.SUCCEEDED && call.arguments.fleet_id === primed().id,
    );
    expect((steered.response_text ?? "").includes(peerWord) || steeredBack).toBe(true);
    const reported = await pollFor(async () => (await threadOf(workspaceId, primed().id))
      .find((turn) => (turn.turn_id === asked.turn_id || turn.actor === `fleet:${directed?.id}`) && (turn.response_text ?? "").includes(peerWord)) ?? null, RUN_TIMEOUT_MS);
    expect(reported).not.toBeNull();
    // Wait for any fleet-steer reply Scout sent back to settle before proof(3) so
    // `taskRequest` cannot fold into an in-flight `fleet:` turn and drop `tool_calls`.
    const settled = await pollFor(
      async () => ((await threadOf(workspaceId, primed().id)).every((t) => turnHasSettled(t.status)) ? true : null),
      RUN_TIMEOUT_MS,
    );
    expect(settled).toBe(true);
  });

  test(proof(3), async () => {
    const page = activePage();
    expect(await tasks()).toEqual([]);
    const asked = await say(page, workspaceId, primed().id, taskRequest);
    assertPassed(classifyTerminalTurn(asked));
    expect(asked.actor).toBe(`steer:${fixtureSubject(PRIME_PERSON)}`);
    expect(messageOf(asked)).toBe(taskRequest);
    const starts = asked.tool_calls?.calls.filter((call) => call.name === "task_start" && call.status === TOOL_CALL_STATUS.SUCCEEDED) ?? [];
    expect(starts).toHaveLength(1);
    const parsedStart = StartedSchema.parse(await callArguments(asked.turn_id, entry(fixture, starts, 0, "task_start").call_id));
    const startedTaskId = entry(fixture, await tasks(), 0, "task").id;

    const initial = await taskDetail(startedTaskId);
    expect(initial.objective).toBe(parsedStart.objective);
    expect(parsedStart.objective).toMatch(/memory_store.*count-to-three.*memory_recall/su);
    expect(initial.questions).toEqual(parsedStart.statements.map((stmt) => ({
      name: `goal.${stmt.id}`,
      question: { instructions: stmt.question, criteria: { true: stmt.yes, false: stmt.no } },
    })));

    const finished = await pollFor(async () => {
      const current = await taskDetail(startedTaskId);
      if (!FINISHED_TASK_STATES.includes(current.state)) return null;
      expect(current.state).toBe(DURABLE_TASK_STATUS.done);
      // The stop report runs in chat. Wait for it before testing a standalone message.
      const thread = await threadOf(workspaceId, primed().id);
      const report = thread.find((turn) => turn.actor === TASK_REPORT_PREFIX + startedTaskId);
      if (!report || !turnHasSettled(report.status)) return null;
      const turns = thread.filter((turn) => turn.actor === `durable_task:${startedTaskId}`);
      if (turns.length === 0 || turns.some((turn) => !turnHasSettled(turn.status))) return null;
      return { current, turns };
    }, TASK_TIMEOUT_MS);
    if (finished === null) throw new Error(`task ${startedTaskId} did not settle`);
    expect(finished.current.usage.decision_calls).toBeGreaterThan(0);
    expect(finished.turns.some((turn) => goalChecks(turn).length > 0)).toBe(true);

    const beforeCalls = (await taskDetail(startedTaskId)).usage.decision_calls;
    const plainToken = uniqueTag();
    const plain = await say(page, workspaceId, primed().id, probeMessage(plainToken));
    assertPassed(classifyTerminalTurn(plain));
    expect(plain.response_text).toContain(probeReply(plainToken));
    expect(toolsCalled(plain)).not.toContain("task_start");
    expect(goalChecks(plain)).toEqual([]);
    expect((await taskDetail(startedTaskId)).usage.decision_calls).toBe(beforeCalls);

    await verifyTaskLifecycleControl(page, startedTaskId);
    expect(fixture.asks_for.map((row) => row.name)).toEqual(["github", "slack"]);
    expect(fixture.repository).toBe("agentsfleet/linkwarden");
  });

  test(proof(4), async () => {
    const page = activePage();
    const cronToken = uniqueTag();
    const createdSchedule = CreatedScheduleSchema.parse(
      await clientFor(PRIME_PERSON).post<unknown>(`${fleetPath()}/schedules`, {
        cron: schedule.cron,
        timezone: "UTC",
        message: tokenMessage(entry(fixture, fixture.remembers, 0, "memory"), cronToken),
        exact_timing: true,
        max_iterations: 1,
      }),
    );
    const woken = await settledTurn(
      workspaceId,
      primed().id,
      (turn) => turn.actor === `cron:${createdSchedule.schedule_id}`,
      180_000,
    );
    if (woken === null) failWith({ kind: VERDICT_KIND.environment, leg: JOURNEY_LEG.run, detail: `scheduler held ${createdSchedule.schedule_id} with no wake` });
    assertPassed(classifyTerminalTurn(woken));
    expect(woken.response_text).toContain(probeReply(cronToken));
    for (const row of await schedules()) await clientFor(PRIME_PERSON).delete(`${fleetPath()}/schedules/${row.schedule_id}`);
    await expect.poll(async () => (await schedules()).length, { timeout: SYNC_TIMEOUT_MS }).toBe(0);

    await page.goto(workspaceHref(workspaceId, `fleets/${primed().id}`));
    await expect(page.getByLabel("Fleet chat").getByText("Woke up on schedule").first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    const afterToken = uniqueTag();
    const answered = await say(page, workspaceId, primed().id, probeMessage(afterToken));
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(afterToken));
  });
});
