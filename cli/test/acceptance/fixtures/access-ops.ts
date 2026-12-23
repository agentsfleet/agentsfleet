/**
 * access-ops.ts — workspace-default fleet access, opt-out restrictions, and
 * `access_restore` approval cards, as a terminal reads them.
 */

import assert from "node:assert/strict";
import { Schema } from "effect";

import { GATE_STATUS } from "../../../src/constants/approvals.ts";
import type { PrimeSession } from "./prime-session.ts";
import { TURN_TIMEOUT_MS, TURN_WAITING, awaitTurn, processed, type Turn } from "./prime-turns.ts";

/** The gate kind an access-restore request raises (`afd_approval::KIND_ACCESS_RESTORE`). */
export const KIND_ACCESS_RESTORE = "access_restore";

/** Effective access statuses (`afd_api_wire::access::status`). */
export const ACCESS_STATUS = {
  allowed: "allowed",
  restricted: "restricted",
} as const;

/** Resource types (`afd_api_wire::access::resource_type`). */
export const ACCESS_RESOURCE_TYPE = {
  app: "app",
  secret: "secret",
  mcp: "mcp",
} as const;

const CONTINUATION_ACTOR_PREFIX = "continuation:";
const CARD_POLL_MS = 2_000;
const APPROVALS = ["fleet", "approvals"] as const;
const FLEET_FLAG = "--fleet";

const AccessEntrySchema = Schema.Struct({
  restriction_id: Schema.NullOr(Schema.String),
  namespace: Schema.String,
  resource_type: Schema.String,
  name: Schema.String,
  label: Schema.String,
  host: Schema.NullOr(Schema.String),
  status: Schema.String,
  pending_gate_id: Schema.NullOr(Schema.String),
  restricted_at: Schema.NullOr(Schema.String),
});
const AccessPageSchema = Schema.Struct({ items: Schema.Array(AccessEntrySchema) });

const RestrictionCreatedSchema = Schema.Struct({
  id: Schema.String,
  namespace: Schema.String,
  name: Schema.String,
  created_at: Schema.String,
});

const CardSchema = Schema.Struct({
  gate_id: Schema.String,
  fleet_id: Schema.String,
  gate_type: Schema.String,
  status: Schema.String,
  proposed_action: Schema.String,
  blast_radius: Schema.String,
  resolved_at: Schema.NullOr(Schema.String),
  resolved_by: Schema.String,
  evidence: Schema.NullOr(Schema.Struct({
    service: Schema.String,
    kind: Schema.String,
  })),
});
const CardPageSchema = Schema.Struct({ items: Schema.Array(CardSchema) });
const DecisionSchema = Schema.Struct({
  gate_id: Schema.String,
  outcome: Schema.String,
  resolved_at: Schema.String,
  resolved_by: Schema.String,
});

export type AccessEntry = typeof AccessEntrySchema.Type;
export type RestrictionCreated = typeof RestrictionCreatedSchema.Type;
export type Card = typeof CardSchema.Type;
export type Decision = typeof DecisionSchema.Type;

/** Every workspace resource reported by `fleet access list --fleet <id>`. */
export async function accessOf(session: PrimeSession, fleetId: string): Promise<ReadonlyArray<AccessEntry>> {
  return Schema.decodeUnknownSync(AccessPageSchema)(
    await session.json(["fleet", "access", "list", FLEET_FLAG, fleetId]),
  ).items;
}

/** The fleet's access entry for `name`; more than one row, or none, fails. */
export async function accessFor(session: PrimeSession, fleetId: string, name: string): Promise<AccessEntry> {
  const entries = await accessOf(session, fleetId);
  const mine = entries.filter((entry) => entry.name === name);
  assert.equal(mine.length, 1, `expected one access entry for ${name}; fleet access list shows ${JSON.stringify(entries)}`);
  return mine[0] as AccessEntry;
}

/** Restricts `name` on `fleetId` via `fleet access restrict`. */
export async function restrictResource(
  session: PrimeSession,
  fleetId: string,
  name: string,
  namespace: "vault" | "mcp" = "vault",
): Promise<RestrictionCreated> {
  return Schema.decodeUnknownSync(RestrictionCreatedSchema)(
    await session.json(["fleet", "access", "restrict", name, FLEET_FLAG, fleetId, "--namespace", namespace]),
  );
}

/** Lifts `restrictionId` on `fleetId` via `fleet access allow`. */
export async function allowRestriction(session: PrimeSession, fleetId: string, restrictionId: string): Promise<void> {
  const res = await session.run(["fleet", "access", "allow", restrictionId, FLEET_FLAG, fleetId]);
  assert.equal(res.code, 0, `fleet access allow exited ${res.code}: ${res.stderr}`);
}

/** The `access_restore` cards `fleet approvals list --fleet` holds for the fleet. */
export async function accessCards(session: PrimeSession, fleetId: string): Promise<ReadonlyArray<Card>> {
  const page = Schema.decodeUnknownSync(CardPageSchema)(await session.json([...APPROVALS, "list", FLEET_FLAG, fleetId]));
  assert.ok(page.items.every((card) => card.fleet_id === fleetId), `the filter let another fleet's card through: ${JSON.stringify(page)}`);
  return page.items.filter((card) => card.gate_type === KIND_ACCESS_RESTORE);
}

/** One card, as `fleet approvals show` prints it. */
export async function showCard(session: PrimeSession, gateId: string): Promise<Card> {
  return Schema.decodeUnknownSync(CardSchema)(await session.json([...APPROVALS, "show", gateId]));
}

/** `fleet approvals approve|deny`, answering the decision the daemon recorded. */
export async function decide(session: PrimeSession, verb: "approve" | "deny", gateId: string): Promise<Decision> {
  return Schema.decodeUnknownSync(DecisionSchema)(await session.json([...APPROVALS, verb, gateId]));
}

export interface Asked {
  readonly card: Card;
  readonly waiting: Turn;
}

/** The one pending restore card raised for `waitingTurnId`, and the waiting turn record. */
export async function raisedCard(session: PrimeSession, fleetId: string, waitingTurnId: string): Promise<Asked> {
  const deadline = Date.now() + TURN_TIMEOUT_MS;
  let pending: ReadonlyArray<Card> = [];
  while (pending.length === 0 && Date.now() < deadline) {
    pending = (await accessCards(session, fleetId)).filter((card) => card.status === GATE_STATUS.pending);
    if (pending.length > 0) break;
    await Bun.sleep(CARD_POLL_MS);
  }
  if (pending.length === 0) {
    throw new Error(`fleet ${fleetId} raised no access_restore card for waiting turn ${waitingTurnId} within ${TURN_TIMEOUT_MS}ms`);
  }
  assert.equal(pending.length, 1, `one request raises one card: ${JSON.stringify(pending)}`);
  const waiting = await awaitTurn(
    session,
    fleetId,
    (turns) => turns.find((turn) => turn.turn_id === waitingTurnId && turn.status === TURN_WAITING),
    `waiting turn ${waitingTurnId} on the card`,
  );
  return { card: pending[0] as Card, waiting };
}

/** The continuation turn written when a card is answered. */
export async function resumedTurn(session: PrimeSession, fleetId: string, waiting: Turn): Promise<Turn> {
  return awaitTurn(
    session,
    fleetId,
    processed((turn) => turn.actor === `${CONTINUATION_ACTOR_PREFIX}${waiting.turn_id}`),
    "answered turn resuming the request",
  );
}

/** Waits for `turnId` to settle, following any continuation turn if it waited. */
export async function awaitSettledOrResumed(
  session: PrimeSession,
  fleetId: string,
  turnId: string,
  what: string,
  timeoutMs: number = TURN_TIMEOUT_MS,
): Promise<Turn> {
  const deadline = Date.now() + timeoutMs;
  const continuation = `${CONTINUATION_ACTOR_PREFIX}${turnId}`;
  const first = await awaitTurn(session, fleetId, (turns) => {
    const resumed = processed((turn) => turn.actor === continuation)(turns);
    if (resumed !== undefined) return resumed;
    const direct = processed((turn) => turn.turn_id === turnId)(turns);
    if (direct !== undefined) return direct;
    return turns.find((turn) => turn.turn_id === turnId && turn.status === TURN_WAITING);
  }, what, timeoutMs);
  if (first.status !== TURN_WAITING) return first;
  return awaitTurn(
    session,
    fleetId,
    processed((turn) => turn.actor === continuation),
    `${what} (continuation)`,
    Math.max(0, deadline - Date.now()),
  );
}
