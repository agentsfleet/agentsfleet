/**
 * prime-stubborn-mule.spec.ts — the task journey.
 *
 * A fleet that keeps going until the job is done: its own model starts a task
 * from a person's message, writes the statements the task is judged against,
 * and the task's runs go on until the completion check answers done. The
 * fleet, what a person types and the four lines this journey proves are
 * `tests/fixtures/fleets/stubborn-mule.json`; each test is named by the line
 * it asserts.
 *
 * A completion check is read where the API records one: the task's own count
 * of decision calls, and the goal checks a turn's run recorded. The same two
 * reads find the task's checks before they are used to find none on a plain
 * message.
 */
import { expect, test } from "@playwright/test";
import { z } from "zod";
import type { TurnDetail } from "@/lib/api/turns";
import { DURABLE_TASK_STATUS } from "@/lib/api/tasks";
import { readDurableTaskActivityHistory } from "@/lib/task-activity";
import { fixtureSubject, signInAs } from "./fixtures/auth";
import { clientFor } from "./fixtures/api-client";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG, turnHasSettled } from "./fixtures/execution";
import { observed, pollFor, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, type PrimedFleet } from "./fixtures/prime-fleets";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { messageOf, PRIME_PERSON, say, threadOf, toolsCalled } from "./fixtures/prime-walk";
import { probeMessage, probeReply } from "./fixtures/probe";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.stubbornMule);
const proof = proofs(fixture, 4);
const request = entry(fixture, fixture.follow_ups, 0, "follow-up");
// The first paragraph asks the conversation to start the task. Only its work goes in the objective.
const objective = entry(fixture, request.split("\n\n"), 1, "task objective");
const STEP_TIMEOUT_MS = 900_000;
// The task's action groups, each with a completion check behind it, on one runner queue.
const TASK_TIMEOUT_MS = 720_000;
const TASK_START = "task_start";
const TASK_INPUT = "task_input";
const GOAL_CHECK = "goal";
const MEMORY_STORE = "memory_store";
const MEMORY_RECALL = "memory_recall";
const MEMORY_KEY = "count-to-three";
const MEMORY_VALUE = "three";
const NOTE_LINE = `${MEMORY_KEY} (note): ${MEMORY_VALUE}`;
// A stored question is its statement's id under the goal namespace, apart from the constant `next_action` (afd_fleet durable_task/decision/compile.rs).
const GOAL_QUESTION_PREFIX = "goal.";
const PERSON_ACTOR_PREFIX = "steer:";
// The statuses a task rests in once its runs are over.
const FINISHED: readonly string[] = [DURABLE_TASK_STATUS.done, DURABLE_TASK_STATUS.blocked, DURABLE_TASK_STATUS.cancelled, DURABLE_TASK_STATUS.exhausted];
const TasksSchema = z.object({items: z.array(z.object({id: z.uuidv7(), title: z.string().min(1), status: z.string()}))});
const Criteria = z.object({true: z.string().min(1), false: z.string().min(1)});
const TaskSchema = z.object({context: z.object({
  objective: z.string(), state: z.string(), checkpoint_generation: z.number().int().nullable(),
  questions: z.array(z.object({name: z.string(), question: z.object({instructions: z.string(), criteria: Criteria})})).min(1),
  usage: z.object({runs: z.number().int(), decision_calls: z.number().int()}),
})});
/** `task_start`'s statements, as the fleet's model wrote them. */
const StartedSchema = z.object({
  source_turn_id: z.uuidv7().nullish(),
  statements: z.array(z.object({
    id: z.string().min(1), question: z.string().min(1),
    yes: z.string().min(1), no: z.string().min(1),
  })).length(1),
});

/** The completion checks a turn's run recorded. */
function goalChecks(turn: TurnDetail): string[] {
  return (readDurableTaskActivityHistory(turn.durable_task_activity)?.items ?? [])
    .filter((item) => item.progress.operation === GOAL_CHECK).map((item) => item.kind);
}

/** Keep only the facts the synthetic task was asked to verify. */
function memoryCalls(turn: TurnDetail) {
  return (turn.tool_calls?.calls ?? []).filter(({name}) => name === MEMORY_STORE || name === MEMORY_RECALL).map(call => {
    const store = call.name === MEMORY_STORE;
    const lines = [call.output_head, call.output_tail].flatMap(text => text?.split("\n") ?? []);
    return {
      name: call.name, status: call.status,
      expected_key: (store ? call.arguments.key : call.arguments.query) === MEMORY_KEY,
      stored_three: store && call.arguments.content === MEMORY_VALUE && lines.includes(`stored ${MEMORY_KEY}`),
      recalled_three: !store && lines.includes(NOTE_LINE),
    };
  });
}

test.describe.serial(`prime fleet ${fixture.name}`, {tag: POST_DEPLOY_TAG}, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let fleet: PrimedFleet | null = null;
  let started: {taskId: string; asked: TurnDetail; statements: z.infer<typeof StartedSchema>["statements"]} | null = null;

  const primed = (): PrimedFleet => {
    if (fleet === null) throw new Error(`${fixture.name} was not created; nothing to walk`);
    return fleet;
  };
  const task = () => {
    if (started === null) throw new Error("the fleet started no task; nothing to read");
    return started;
  };
  const tasksPath = (): string => `/v1/workspaces/${workspaceId}/fleets/${primed().id}/durable_tasks`;
  const tasks = async () => TasksSchema.parse(await observed(JOURNEY_LEG.observe, () => clientFor(PRIME_PERSON).get<unknown>(tasksPath()))).items;
  const detail = async () => TaskSchema.parse(await observed(JOURNEY_LEG.observe, () =>
    clientFor(PRIME_PERSON).get<unknown>(`${tasksPath()}/${task().taskId}`))).context;

  test.beforeAll(async () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture));
  });

  test.afterAll(async () => {
    if (fleet) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
  });

  test(proof(0), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    expect(await tasks(), "a new fleet has no task").toEqual([]);
    const asked = await say(page, workspaceId, primed().id, request);
    assertPassed(classifyTerminalTurn(asked));
    expect(asked.actor).toBe(`${PERSON_ACTOR_PREFIX}${fixtureSubject(PRIME_PERSON)}`);
    expect(memoryCalls(asked), "the conversation leaves the memory work to the task").toEqual([]);
    const accepted = asked.tool_calls?.calls.filter(call => call.name === TASK_START && call.status === TOOL_CALL_STATUS.SUCCEEDED) ?? [];
    expect(accepted, `one successful task start among ${toolsCalled(asked).join(", ") || "no tools"}`).toHaveLength(1);
    const startedCall = entry(fixture, accepted, 0, "successful start");
    const call = StartedSchema.parse(startedCall.arguments);
    if (call.source_turn_id != null) expect(call.source_turn_id).toBe(asked.turn_id);
    const listed = await tasks();
    expect(listed, "one message starts one task").toHaveLength(1);
    started = {taskId: entry(fixture, listed, 0, "task").id, asked, statements: call.statements};
  });

  test(proof(1), async () => {
    const {objective: stored, questions} = await detail();
    // The setting-up turn and the task's own work have distinct sources.
    expect(messageOf(task().asked)).toBe(request);
    expect(stored).toBe(objective);
    expect(questions).toEqual(task().statements.map((statement) => ({
      name: `${GOAL_QUESTION_PREFIX}${statement.id}`,
      question: {instructions: statement.question, criteria: {true: statement.yes, false: statement.no}},
    })));
    const statement = entry(fixture, task().statements, 0, "completion statement");
    expect(statement.yes).toContain(MEMORY_RECALL);
    expect(statement.yes).toContain(NOTE_LINE);
  });

  test(proof(2), async () => {
    // The fleet's list holds unfinished work only, so a task's ending is read by its identity.
    const finished = await pollFor(async () => {
      const current = await detail();
      if (!FINISHED.includes(current.state)) return null;
      const actor = `durable_task:${task().taskId}`;
      const turns = (await threadOf(workspaceId, primed().id)).filter(turn => turn.actor === actor).reverse();
      // The decision can finish before the runner settles its tool trace.
      const ran = current.state === DURABLE_TASK_STATUS.done || current.usage.runs > 0;
      if ((ran && turns.length === 0) || turns.some(turn => !turnHasSettled(turn.status))) return null;
      return {current, turns};
    }, TASK_TIMEOUT_MS);
    if (finished === null) throw new Error(`no settled result for task ${task().taskId} after ${TASK_TIMEOUT_MS / 1000} s; last state ${(await detail()).state}`);
    const {current: {state, usage, checkpoint_generation, questions}, turns} = finished;
    const checked = turns.filter((turn) => goalChecks(turn).length > 0);
    const evidence = turns.map(turn => ({
      turn_id: turn.turn_id,
      status: turn.status,
      activity: readDurableTaskActivityHistory(turn.durable_task_activity)?.items.map(({progress}) => [progress.operation, progress.phase]),
      memory_calls: memoryCalls(turn),
    }));
    // Preserve the fixture's observed actions before teardown. Tool payloads stay out of the report.
    await test.info().attach("task-completion-evidence", {contentType: "application/json", body: JSON.stringify({
      state, usage, checkpoint_generation,
      // This dedicated synthetic fleet authored these criteria from the fixture’s two public messages.
      objective: finished.current.objective, questions, turns: evidence,
    })});
    expect(state).toBe(DURABLE_TASK_STATUS.done);
    const calls = evidence.flatMap(turn => turn.memory_calls).filter(call => call.status === TOOL_CALL_STATUS.SUCCEEDED);
    const writes = calls.filter(call => call.name === MEMORY_STORE);
    expect(writes, "the task successfully stores the requested note once").toHaveLength(1);
    const write = entry(fixture, writes, 0, "successful store");
    expect(write).toMatchObject({expected_key: true, stored_three: true});
    expect(calls.slice(calls.indexOf(write) + 1), "a later successful recall returns the requested note").toContainEqual(
      expect.objectContaining({name: MEMORY_RECALL, recalled_three: true}),
    );
    expect(await tasks(), "a finished task leaves the fleet's unfinished work").toEqual([]);
    expect(usage.runs, "the task ran").toBeGreaterThan(0);
    expect(usage.decision_calls, "a completion check judged it").toBeGreaterThan(0);
    expect(checked.length, "a task run's turn records its completion check").toBeGreaterThan(0);
    expect(checked.map((turn) => turn.turn_id)).not.toContain(task().asked.turn_id);
  });

  test(proof(3), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const before = (await detail()).usage.decision_calls;
    const token = uniqueTag();
    const plain = await say(page, workspaceId, primed().id, probeMessage(token));
    assertPassed(classifyTerminalTurn(plain));
    expect(plain.response_text).toContain(probeReply(token));
    expect(toolsCalled(plain)).not.toContain(TASK_START);
    expect(toolsCalled(plain)).not.toContain(TASK_INPUT);
    expect(goalChecks(plain)).toEqual([]);
    expect((await detail()).usage.decision_calls).toBe(before);
    expect(await tasks(), "plain chat starts no task").toEqual([]);
  });
});
