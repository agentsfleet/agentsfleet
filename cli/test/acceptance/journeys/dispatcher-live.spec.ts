// The dispatcher journey, from a terminal: cron schedule, signed webhook,
// steering scout, and starting a durable task.
// Reads `tests/fixtures/fleets/dispatcher.json` and `scout.json`.

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { Schema } from "effect";

import { ACCEPTANCE_TARGET_ENV } from "../fixtures/constants.ts";
import { refusalCode } from "../fixtures/negatives.ts";
import { entry, field, primeFleet as primeFixture, said, wake } from "../fixtures/prime-fleets.ts";
import { isLive, ownWorkspace, primeFleet, primeSession, storeSecret } from "../fixtures/prime-session.ts";
import { awaitTurn, processed, runWord, steer, steerForReply, turnsOf, type Turn } from "../fixtures/prime-turns.ts";
import { SCHEDULE_STATUS } from "../../../src/commands/schedule/read.ts";
import { REJECTION_CODE } from "../../../src/constants/rejection.ts";
import { EXIT_CODE } from "../../../src/errors/index.ts";

const fixture = primeFixture("dispatcher");
const peer = primeFixture(entry(fixture.steers, 0, "steered fleet"));
const webhookAsk = entry(fixture.follow_ups, 1, "webhook follow-up");
const steerAsk = entry(fixture.follow_ups, 2, "fleet-steer follow-up");
const startTask = entry(fixture.follow_ups, 3, "durable task follow-up");
const webhook = wake(fixture, "webhook");
const webhookSource = field(webhook.source, "webhook source");
const webhookSecret = field(webhook.secret_name, "webhook secret name");
const cron = `0 0 * * ${(new Date().getUTCDay() + 3) % 7}`;
const WORKSPACE = `fixture-cli-${fixture.journey}`;
const SETUP_TIMEOUT_MS = 720_000;
const STEP_TIMEOUT_MS = 480_000;
const TASK_TIMEOUT_MS = 420_000;
const SCHEDULE = ["fleet", "schedule"] as const;
const TRIGGERS = ["fleet", "triggers"] as const;

const SchedulePageSchema = Schema.Struct({
  schedules: Schema.Array(Schema.Struct({ schedule_id: Schema.String, fleet_id: Schema.String, cron: Schema.String, status: Schema.String })),
});
const ScheduleDeletedSchema = Schema.Struct({ deleted: Schema.Literal(true), schedule_id: Schema.String });
const TriggerPageSchema = Schema.Struct({
  items: Schema.Array(Schema.Struct({ id: Schema.String, kind: Schema.String, source: Schema.String, url: Schema.NullOr(Schema.String) })),
});
const TriggerDeletedSchema = Schema.Struct({ deleted: Schema.Literal(true), trigger_id: Schema.String });
const taskTurn = (turn: Turn): boolean => turn.actor.startsWith("durable_task:");

if (!isLive) {
  describe("journeys/dispatcher-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else {
  describe("dispatcher: schedules, webhooks, fleet steering, and durable tasks", () => {
    const session = primeSession(ownWorkspace(WORKSPACE));
    const peerWord = runWord("scout");
    let fleetId = "";
    let peerId = "";

    const schedules = async () => Schema.decodeUnknownSync(SchedulePageSchema)(await session.json([...SCHEDULE, "list", fleetId])).schedules;
    const triggers = async () => Schema.decodeUnknownSync(TriggerPageSchema)(await session.json([...TRIGGERS, "list", fleetId])).items;

    beforeAll(async () => {
      // Register secret teardown before fleets so `afterAll` (LIFO) always deletes
      // fleets and their triggers before removing `webhookSecret`.
      await storeSecret(
        session,
        webhookSecret,
        { webhook_secret: crypto.randomBytes(24).toString("hex") },
        "webhook_secret",
      );
      const [workerResult, createdResult] = await Promise.allSettled([
        primeFleet(
          session,
          peer,
          `Today's word is ${peerWord}. When asked for today's word, state ${peerWord} directly in your reply text.`,
        ),
        primeFleet(session, fixture),
      ]);
      const failures = [workerResult, createdResult]
        .filter((r): r is PromiseRejectedResult => r.status === "rejected")
        .map((r) => r.reason);
      if (failures.length === 1) throw failures[0];
      if (failures.length > 1) throw new AggregateError(failures, "dispatcher-live setup failed");
      if (workerResult.status !== "fulfilled" || createdResult.status !== "fulfilled") {
        throw new Error("unreachable: settled fleet results missing");
      }
      const worker = workerResult.value;
      const created = createdResult.value;
      peerId = worker.fleet_id;
      fleetId = created.fleet_id;
      await Promise.all([
        awaitTurn(session, peerId, processed((t) => t.turn_id === worker.turn_id), "peer first turn"),
        awaitTurn(session, fleetId, processed((t) => t.turn_id === created.turn_id), "dispatcher first turn"),
      ]);
      session.onClose(async () => {
        for (const row of await schedules()) await session.json([...SCHEDULE, "delete", fleetId, row.schedule_id]);
      });
    }, SETUP_TIMEOUT_MS);

    it("adds and deletes a schedule and a signed webhook trigger via CLI", async () => {
      assert.deepEqual(await schedules(), []);
      await session.json([...SCHEDULE, "create", fleetId, "--cron", cron, "--timezone", "UTC", "--message", "Say what woke you"]);
      const addedSchedule = entry((await schedules()).filter((r) => r.cron === cron), 0, "schedule");
      assert.equal(addedSchedule.status, SCHEDULE_STATUS.active);
      assert.equal(Schema.decodeUnknownSync(ScheduleDeletedSchema)(await session.json([...SCHEDULE, "delete", fleetId, addedSchedule.schedule_id])).schedule_id, addedSchedule.schedule_id);
      assert.deepEqual(await schedules(), []);

      await steer(session, fleetId, said(webhookAsk,
        "Verify deliveries with the body-hex-sha256 scheme on the x-hub-signature-256 header. Call trigger_add once and reply in one line."));
      const addedTrigger = entry((await triggers()).filter((r) => r.kind === "webhook" && r.source === webhookSource), 0, "trigger");
      assert.ok(addedTrigger.url?.endsWith(`/v1/webhooks/${fleetId}/${webhookSource}`));
      assert.equal(Schema.decodeUnknownSync(TriggerDeletedSchema)(await session.json([...TRIGGERS, "delete", fleetId, addedTrigger.id])).trigger_id, addedTrigger.id);
      assert.deepEqual(await triggers(), []);
    }, STEP_TIMEOUT_MS);

    it("steers scout with fleet identity and reports her word back", async () => {
      await steer(session, fleetId, said(steerAsk,
        `${peer.name}'s fleet_id is ${peerId}. Call fleet_steer once and reply immediately without calling schedule, sleep, or setting a timer.`));
      await awaitTurn(session, peerId, processed((t) => t.actor === `fleet:${fleetId}`), "turn sent by dispatcher");
      const reply = await steerForReply(session, `@${fixture.name}`,
        said(steerAsk, `${peer.name}'s fleet_id is ${peerId}. Read its chat with fleet_activity and repeat the word it said. Do not call schedule, sleep, or set a timer.`));
      assert.ok(reply.includes(peerWord), `did not report peer word (${peerWord}): ${reply}`);

      const refused = await session.run(["fleet", "steer", `@${peer.name}-missing`, steerAsk, "--json"]);
      assert.equal(refused.code, EXIT_CODE.ValidationError);
      assert.equal(refusalCode(refused), REJECTION_CODE.invalidArgument);
    }, STEP_TIMEOUT_MS);

    it("starts a durable task whose runs settle as continuation turns", async () => {
      assert.deepEqual((await turnsOf(session, fleetId)).filter(taskTurn), []);
      const askedIn = await steer(session, fleetId, startTask);
      const ran = await awaitTurn(session, fleetId, processed(taskTurn), "answered task turn", TASK_TIMEOUT_MS);
      assert.equal(ran.event_type, "continuation");
      assert.notEqual(ran.turn_id, askedIn);
      const tasks = new Set((await turnsOf(session, fleetId)).filter(taskTurn).map((t) => t.actor));
      assert.equal(tasks.size, 1);
    }, SETUP_TIMEOUT_MS);
  });
}
