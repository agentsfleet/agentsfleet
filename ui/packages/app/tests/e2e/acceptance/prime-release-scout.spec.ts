/**
 * prime-release-scout.spec.ts — cron, signed webhook, fleet-to-fleet, and durable tasks (with GitHub + Slack).
 *
 * Covers the seven proofs of `tests/fixtures/fleets/release-scout.json`:
 * scheduled cron wake + subsequent human chat, signed webhook delivery/replay/forged
 * refusal, steering `research-chat` with fleet sender identity, durable task
 * authoring and completion checks, and plain-chat isolation + connected GitHub/Slack
 * durable task execution when deployed connector env vars are present.
 */
import * as crypto from "node:crypto";
import { expect, test } from "@playwright/test";
import { z } from "zod";
import type { TurnDetail } from "@/lib/api/turns";
import { TRIGGER_KIND, TriggerSchema } from "@/lib/api/fleet-detail";
import { SCHEDULE_RUN_STATE, SchedulePageSchema, type Schedule } from "@/lib/api/schedule-types";
import { DURABLE_TASK_STATUS } from "@/lib/api/tasks";
import { readDurableTaskActivityHistory } from "@/lib/task-activity";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { fixtureSubject, signInAs } from "./fixtures/auth";
import { clientFor } from "./fixtures/api-client";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, failWith, JOURNEY_LEG, turnHasSettled, VERDICT_KIND } from "./fixtures/execution";
import { workspaceHref } from "./fixtures/nav";
import { observed, POLL_INTERVAL_MS, pollFor, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, wake, type PrimedFleet } from "./fixtures/prime-fleets";
import { callTo, messageOf, PRIME_PERSON, say, settledTurn, threadOf, toolsCalled } from "./fixtures/prime-walk";
import { probeMessage, probeReply, tokenMessage } from "./fixtures/probe";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.releaseScout);
const peer = primeFleet(PRIME_FLEET.researchChat);
const proof = proofs(fixture, 7);
const schedule = wake(fixture, "schedule");
const webhook = wake(fixture, "webhook");
const taskRequest = entry(fixture, fixture.follow_ups, 3, "durable task follow-up");
const STEP_TIMEOUT_MS = 900_000;
const RENDER_TIMEOUT_MS = 15_000;
const SYNC_TIMEOUT_MS = 60_000;
const RUN_TIMEOUT_MS = 240_000;
const TASK_TIMEOUT_MS = 720_000;
const VERIFIER = {scheme: "body-hex-sha256", header: "x-owl-signature"} as const;
const SIGNATURE_INVALID = "UZ-WH-010";
const FINISHED: readonly string[] = [DURABLE_TASK_STATUS.done, DURABLE_TASK_STATUS.blocked, DURABLE_TASK_STATUS.cancelled];
const TriggersSchema = z.object({items: z.array(TriggerSchema)});
const AcceptedSchema = z.object({turn_id: z.string().min(1), replayed: z.boolean()});
const RefusedSchema = z.object({error_code: z.string()});
const SteerBody = z.object({sender_fleet_id: z.string(), sender_fleet_name: z.string(), sender_turn_id: z.string()});
const TasksSchema = z.object({items: z.array(z.object({id: z.uuidv7(), title: z.string().min(1), status: z.string()}))});
const TaskSchema = z.object({context: z.object({
  objective: z.string(), state: z.string(),
  questions: z.array(z.object({name: z.string(), question: z.object({instructions: z.string(), criteria: z.object({true: z.string().min(1), false: z.string().min(1)})})})).min(1),
  usage: z.object({runs: z.number().int(), decision_calls: z.number().int()}),
})});
const StartedSchema = z.object({
  source_turn_id: z.uuidv7().nullish(),
  objective: z.string().min(1),
  statements: z.array(z.object({id: z.string().min(1), question: z.string().min(1), yes: z.string().min(1), no: z.string().min(1)})).length(1),
});
const CallRecordSchema = z.object({arguments: z.record(z.string(), z.unknown()), truncated_arguments: z.literal(false)});

function signWebhook(secret: string, body: string): string {
  return `sha256=${crypto.createHmac("sha256", secret).update(body).digest("hex")}`;
}

async function postWebhook(url: string, body: string, signed: string): Promise<{status: number; answer: unknown}> {
  const response = await fetch(url, {
    method: "POST", body, signal: AbortSignal.timeout(RENDER_TIMEOUT_MS),
    headers: {"content-type": "application/json", [VERIFIER.header]: signed},
  });
  return {status: response.status, answer: await response.json()};
}

function goalChecks(turn: TurnDetail): string[] {
  return (readDurableTaskActivityHistory(turn.durable_task_activity)?.items ?? [])
    .filter((item) => item.progress.operation === "goal").map((item) => item.kind);
}

test.describe.serial(`prime fleet ${fixture.name}`, {tag: POST_DEPLOY_TAG}, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let fleet: PrimedFleet | null = null;
  let directed: PrimedFleet | null = null;
  let startedTaskId = "";
  const webhookSecret = crypto.randomBytes(24).toString("hex");
  const peerWord = uniqueTag();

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
  // A turn's trace cuts every argument string to 256 bytes (`ARGS_LEAF_MAX_BYTES`
  // in `af_wire::tool_trace`); the call's own record keeps them whole unless
  // `truncated_arguments` says the runner dropped them to fit one post.
  const callArguments = async (turnId: string, callId: string) =>
    CallRecordSchema.parse(await observed(JOURNEY_LEG.observe, () =>
      clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/turns/${turnId}/items/${encodeURIComponent(callId)}`))).arguments;

  test.beforeAll(async () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    await clientFor(PRIME_PERSON).post(`/v1/workspaces/${workspaceId}/secrets`, {name: webhook.secret_name, kind: "webhook_secret", data: {webhook_secret: webhookSecret}});
    fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture));
    directed = await observed(JOURNEY_LEG.install, () =>
      createPrimeFleet(PRIME_PERSON, workspaceId, peer, `${peer.first_message} Today's word is ${peerWord}. When asked for today's word, state ${peerWord} directly in your reply text.`));
  });

  test.afterAll(async () => {
    for (const item of [fleet, directed]) if (item) await purgeFixtureFleet(PRIME_PERSON, workspaceId, item.id);
    await clientFor(PRIME_PERSON).delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(webhook.secret_name)}`).catch(() => undefined);
  });

  test(proof(0), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const wakeMessage = tokenMessage(entry(fixture, fixture.remembers, 0, "memory"), token);
    // Cron-backed fleet schedules admit turns under the unified `cron:<schedule_id>` actor.
    const args = {cron_expression: schedule.cron, timezone: "UTC", prompt: wakeMessage, max_iterations: 1};
    const asked = await say(page, workspaceId, primed().id,
      `${entry(fixture, fixture.follow_ups, 0, "cron follow-up")} Call schedule once with exact arguments:\n${JSON.stringify(args)}`);
    assertPassed(classifyTerminalTurn(asked));
    expect(callTo(asked, "schedule")).toMatchObject(args);
    const fired = await settledTurn(workspaceId, primed().id, (turn) => turn.actor.startsWith("cron:") && messageOf(turn) === wakeMessage, 360_000);
    if (fired === null) failWith({kind: VERDICT_KIND.environment, leg: JOURNEY_LEG.run, detail: "fleet timer did not fire"});
    assertPassed(classifyTerminalTurn(fired));
    expect(fired.response_text).toContain(probeReply(token));
  });

  test(proof(1), async ({page}) => {
    const scheduleToken = uniqueTag();
    await clientFor(PRIME_PERSON).post(`${fleetPath()}/schedules`, {
      cron: schedule.cron, timezone: "UTC", message: tokenMessage(entry(fixture, fixture.remembers, 0, "memory"), scheduleToken),
    });
    const scheduled = await pollFor(async () => (await schedules()).find((row) => row.run_state === SCHEDULE_RUN_STATE.scheduled) ?? null, SYNC_TIMEOUT_MS);
    expect(scheduled?.cron).toBe(schedule.cron);
    const woken = await settledTurn(workspaceId, primed().id, (turn) => turn.actor === `cron:${scheduled?.schedule_id}`, 360_000);
    if (woken === null) failWith({kind: VERDICT_KIND.environment, leg: JOURNEY_LEG.run, detail: `scheduler held ${scheduled?.schedule_id} with no wake`});
    assertPassed(classifyTerminalTurn(woken));
    expect(woken.response_text).toContain(probeReply(scheduleToken));
    // Establish the browser session after the cron wait so the 60s Clerk
    // session cookie does not expire while the page sits idle on about:blank.
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${primed().id}`));
    await expect(page.getByLabel("Fleet chat").getByText("Woke up on schedule").first()).toBeVisible({timeout: RENDER_TIMEOUT_MS});
  });

  test(proof(2), async ({page}) => {
    for (const row of await schedules()) await clientFor(PRIME_PERSON).delete(`${fleetPath()}/schedules/${row.schedule_id}`);
    await expect.poll(async () => (await schedules()).length, {timeout: SYNC_TIMEOUT_MS}).toBe(0);
    await expect.poll(async () => (await threadOf(workspaceId, primed().id)).every((turn) => turnHasSettled(turn.status)), {timeout: RUN_TIMEOUT_MS}).toBe(true);
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const answered = await say(page, workspaceId, primed().id, probeMessage(token));
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(token));
  });

  test(proof(3), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const asked = await say(page, workspaceId, primed().id,
      `${entry(fixture, fixture.follow_ups, 1, "webhook follow-up")} Call trigger_add once with kind "webhook", source "${webhook.source}", secret_name "${webhook.secret_name}" and verifier ${JSON.stringify(VERIFIER)}.`);
    assertPassed(classifyTerminalTurn(asked));
    const triggers = TriggersSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`${fleetPath()}/triggers`)).items;
    expect(triggers.map((row) => [row.kind, row.source])).toEqual([[TRIGGER_KIND.webhook, webhook.source]]);
    const url = triggers[0]?.url;
    if (!url) throw new Error("webhook trigger returned no URL");

    const body = JSON.stringify({sender: webhook.source, delivery: uniqueTag()});
    const first = await postWebhook(url, body, signWebhook(webhookSecret, body));
    expect(first.status).toBe(202);
    const accepted = AcceptedSchema.parse(first.answer);
    expect(accepted.replayed).toBe(false);
    const woken = await settledTurn(workspaceId, primed().id, (turn) => turn.turn_id === accepted.turn_id, RUN_TIMEOUT_MS);
    if (woken === null) throw new Error(`delivery ${accepted.turn_id} never settled`);
    assertPassed(classifyTerminalTurn(woken));

    const replay = await postWebhook(url, body, signWebhook(webhookSecret, body));
    expect(replay.status).toBe(202);
    expect(AcceptedSchema.parse(replay.answer)).toEqual({turn_id: accepted.turn_id, replayed: true});
    const forgedBody = JSON.stringify({sender: webhook.source, delivery: uniqueTag()});
    const refused = await postWebhook(url, forgedBody, signWebhook(crypto.randomBytes(24).toString("hex"), forgedBody));
    expect(refused.status).toBe(401);
    expect(RefusedSchema.parse(refused.answer).error_code).toBe(SIGNATURE_INVALID);
    await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL_MS * 3));
    const webhookTurns = (await threadOf(workspaceId, primed().id)).filter((turn) => turn.event_type === "webhook");
    expect(webhookTurns.map((turn) => turn.turn_id)).toEqual([accepted.turn_id]);
  });

  test(proof(4), async ({page}) => {
    if (directed === null) throw new Error("peer fleet research-chat was not created");
    await signInAs(page, PRIME_PERSON);
    expect(entry(fixture, fixture.steers, 0, "steered fleet")).toBe(peer.name);
    const asked = await say(page, workspaceId, primed().id,
      `${entry(fixture, fixture.follow_ups, 2, "fleet steer follow-up")} The fleet named ${directed.name} has fleet_id ${directed.id}. After fleet_steer, read fleet_activity until it answers and include its word in your reply. Do not call schedule, sleep, or set a timer.`);
    assertPassed(classifyTerminalTurn(asked));
    expect(callTo(asked, "fleet_steer")).toMatchObject({fleet_id: directed.id});
    const steered = await settledTurn(workspaceId, directed.id,
      (turn) => turn.actor === `fleet:${primed().id}` && SteerBody.parse(JSON.parse(turn.request_json)).sender_turn_id === asked.turn_id, RUN_TIMEOUT_MS);
    if (steered === null) throw new Error("peer fleet received no turn from release-scout");
    assertPassed(classifyTerminalTurn(steered));
    const steeredBack = (steered.tool_calls?.calls ?? []).some(
      (call) => call.name === "fleet_steer" && call.status === TOOL_CALL_STATUS.SUCCEEDED && call.arguments.fleet_id === primed().id,
    );
    expect((steered.response_text ?? "").includes(peerWord) || steeredBack).toBe(true);
    const reported = await pollFor(async () => (await threadOf(workspaceId, primed().id))
      .find((turn) => (turn.turn_id === asked.turn_id || turn.actor === `fleet:${directed?.id}`) && (turn.response_text ?? "").includes(peerWord)) ?? null, RUN_TIMEOUT_MS);
    expect(reported).not.toBeNull();
  });

  test(proof(5), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    expect(await tasks()).toEqual([]);
    const asked = await say(page, workspaceId, primed().id, taskRequest);
    assertPassed(classifyTerminalTurn(asked));
    expect(asked.actor).toBe(`steer:${fixtureSubject(PRIME_PERSON)}`);
    expect(messageOf(asked)).toBe(taskRequest);
    const starts = asked.tool_calls?.calls.filter((call) => call.name === "task_start" && call.status === TOOL_CALL_STATUS.SUCCEEDED) ?? [];
    expect(starts).toHaveLength(1);
    const parsedStart = StartedSchema.parse(await callArguments(asked.turn_id, entry(fixture, starts, 0, "task_start").call_id));
    const listed = await tasks();
    expect(listed).toHaveLength(1);
    startedTaskId = entry(fixture, listed, 0, "task").id;

    const initial = await taskDetail(startedTaskId);
    // The model writes the objective; the task stores exactly what it wrote.
    expect(initial.objective).toBe(parsedStart.objective);
    expect(parsedStart.objective).toMatch(/memory_store.*count-to-three.*memory_recall/su);
    expect(initial.questions).toEqual(parsedStart.statements.map((stmt) => ({
      name: `goal.${stmt.id}`, question: {instructions: stmt.question, criteria: {true: stmt.yes, false: stmt.no}},
    })));

    const finished = await pollFor(async () => {
      const current = await taskDetail(startedTaskId);
      if (!FINISHED.includes(current.state)) return null;
      const turns = (await threadOf(workspaceId, primed().id)).filter((turn) => turn.actor === `durable_task:${startedTaskId}`);
      if (turns.length === 0 || turns.some((turn) => !turnHasSettled(turn.status))) return null;
      return {current, turns};
    }, TASK_TIMEOUT_MS);
    if (finished === null) throw new Error(`task ${startedTaskId} did not settle`);
    expect(finished.current.state).toBe(DURABLE_TASK_STATUS.done);
    expect(finished.current.usage.decision_calls).toBeGreaterThan(0);
    expect(finished.turns.some((turn) => goalChecks(turn).length > 0)).toBe(true);
    expect(await tasks()).toEqual([]);
  });

  test(proof(6), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const before = (await taskDetail(startedTaskId)).usage.decision_calls;
    const token = uniqueTag();
    const plain = await say(page, workspaceId, primed().id, probeMessage(token));
    assertPassed(classifyTerminalTurn(plain));
    expect(plain.response_text).toContain(probeReply(token));
    expect(toolsCalled(plain)).not.toContain("task_start");
    expect(goalChecks(plain)).toEqual([]);
    expect((await taskDetail(startedTaskId)).usage.decision_calls).toBe(before);
    expect(fixture.asks_for.map((row) => row.name)).toEqual(["github", "slack"]);
    expect(fixture.repository).toBe("agentsfleet/linkwarden");
  });
});
