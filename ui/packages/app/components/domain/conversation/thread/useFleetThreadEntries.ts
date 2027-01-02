"use client";

import { useCallback, useMemo, useRef } from "react";
import type { ThreadMessageLike } from "@assistant-ui/react";

import { ENTRY_KIND, groupThreadTurns, type ThreadEntry } from "@/lib/turns/turn-grouping";
import { FLEET_ACTIVITY } from "@/lib/turns/fleet-activity";
import { answeredQuestions } from "@/lib/turns/turn-gate-state";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { SAVE_NOTICE_RESUMED_META } from "@/lib/turns/turn-save-notices";
import { AGENTSFLEET_TURN_STATUS, type FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { toReplyMessage } from "../../activity/replies/fleetReplyMessage";

// What the thread actually renders: the stream's turns with each run of
// identical activity folded into one entry. Kept out of `FleetThread` because
// that file is at its length cap and this is a self-contained derivation —
// turns in, render entries out, no component state involved.

/** Custom-metadata key the renderer reads a group's members back off. The
 * count and time span are derived from the members, not carried separately. */
export const GROUP_META = {
  MEMBERS: "groupMembers",
} as const;

export const RENDER_KIND_KEY = "renderKind";
export const RENDER_KIND = {
  TRIGGER: "trigger",
} as const;

/** A reply row's id is its trigger's id with this suffix. */
export const REPLY_ID_SUFFIX = ":reply";

const SPLIT = {
  TRIGGER: "trigger",
  REPLY: "reply",
} as const;

type TriggerEntry = { kind: typeof SPLIT.TRIGGER; key: string; turn: FleetTurn };

export type FleetThreadEntry =
  | ThreadEntry
  | TriggerEntry
  | { kind: typeof SPLIT.REPLY; key: string; turn: FleetTurn; requestActor: string };

export type FleetThreadEntries = {
  entries: FleetThreadEntry[];
  convertEntry: (entry: FleetThreadEntry) => ThreadMessageLike;
};

/**
 * Group the ordered turn array and expose the runtime's message converter.
 * Memoized on the array identity: the stream hands back a fresh array only
 * when something actually changed, so grouping re-runs exactly then.
 */
export function useFleetThreadEntries(
  turns: FleetTurn[],
  convertTurn: (turn: FleetTurn) => ThreadMessageLike,
): FleetThreadEntries {
  const previous = useRef<Projection | null>(null);
  const entries = useMemo(() => {
    const projection = projectTurns(turns, previous.current, convertTurn);
    previous.current = projection;
    return projection.entries;
  }, [turns, convertTurn]);
  const convertEntry = useCallback(
    (entry: FleetThreadEntry): ThreadMessageLike => {
      switch (entry.kind) {
        case SPLIT.TRIGGER:
          return withCustom(convertTurn(entry.turn), {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER});
        case SPLIT.REPLY:
          return toReplyMessage(convertTurn(entry.turn), entry.turn, entry.requestActor);
        case ENTRY_KIND.GROUP:
          return groupMessage(entry.turns, entry.key, convertTurn);
        case ENTRY_KIND.SAVE_NOTICE:
          return withCustom(convertTurn(entry.turn), {[SAVE_NOTICE_RESUMED_META]: entry.resumed});
        default:
          // A row the fleet itself wrote is already its own reply.
          return entry.turn.role === "assistant"
            ? toReplyMessage(convertTurn(entry.turn), entry.turn)
            : convertTurn(entry.turn);
      }
    },
    [convertTurn],
  );
  return { entries, convertEntry };
}

type Projection = {
  turns: FleetTurn[];
  answers: Map<FleetTurn, FleetTurn>;
  grouped: ThreadEntry[];
  triggers: Map<string, TriggerEntry>;
  entries: FleetThreadEntry[];
};

// An operator turn with its own reply splits into two rows. While only the final
// turn changes, the prefix cannot regroup. Check identity, not just length:
// an older edit, replay, save notice or prepend must still take the full path.
function projectTurns(turns: FleetTurn[], prior: Projection | null, convert: (turn: FleetTurn) => ThreadMessageLike): Projection {
  const tail = turns.at(-1);
  const last = prior?.turns.at(-1);
  if (prior && tail?.role === "user" && last?.role === "user" && tail.id === last.id &&
      tail.status !== FLEET_ACTIVITY.status && last.status !== FLEET_ACTIVITY.status && turns.length === prior.turns.length &&
      turns.every((turn, i) => i === turns.length - 1 || turn === prior.turns[i])) {
    if (tail === last) return prior;
    const entry = {kind: ENTRY_KIND.SINGLE, key: tail.id, turn: tail} as const;
    const pair = expandedOnce(entry, prior.triggers, convert);
    if (pair[0]?.kind === SPLIT.TRIGGER && pair[0] === prior.entries.at(-2) && pair[1]?.kind === SPLIT.REPLY) {
      const entries = prior.entries.slice();
      entries[entries.length - 1] = pair[1];
      return {...prior, turns, entries, grouped: prior.grouped.with(-1, entry)};
    }
  }
  const answers = new Map<FleetTurn, FleetTurn>();
  const grouped = groupThreadTurns(presentAnswers(turns, answers, prior), prior?.grouped);
  const triggers = new Map<string, TriggerEntry>();
  const held = prior?.triggers ?? triggers;
  const entries = grouped.flatMap(entry => expandedOnce(entry, held, convert));
  for (const entry of entries) if (entry.kind === SPLIT.TRIGGER) triggers.set(entry.key, entry);
  return {turns, answers, grouped, triggers, entries};
}

// Keep the stream immutable. Reuse the same displayed question while its
// answer is present so a later chunk doesn't repaint the settled history.
function presentAnswers(turns: FleetTurn[], answers: Map<FleetTurn, FleetTurn>, prior: Projection | null): FleetTurn[] {
  const answered = answeredQuestions(turns);
  if (!answered.size) return turns;
  return turns.map(turn => {
    if (!turn.questionKey || !answered.has(turn.questionKey)
        || turn.status !== AGENTSFLEET_TURN_STATUS.WAITING || turn.failureLabel) return turn;
    const shown = prior?.answers.get(turn) ?? {...turn, outcome: OUTCOME.ANSWERED};
    answers.set(turn, shown);
    return shown;
  });
}

// The expansion of each grouped entry, kept for as long as that entry object
// lives. `groupThreadTurns` hands back an unchanged entry by reference, and
// assistant-ui caches each converted message by the object it was handed
// (core `thread-message-converter.ts`); building fresh trigger and reply
// wrappers per frame would re-convert every settled turn on every chunk. Keyed
// weakly, so an entry the stream replaced takes its expansion with it.
const EXPANDED = new WeakMap<ThreadEntry, FleetThreadEntry[]>();

function expandedOnce(
  entry: ThreadEntry,
  triggers: ReadonlyMap<string, TriggerEntry>,
  convertTurn: (turn: FleetTurn) => ThreadMessageLike,
): FleetThreadEntry[] {
  const held = EXPANDED.get(entry);
  if (held !== undefined) return held;
  const expanded = expandEntry(entry, triggers.get(entry.key), convertTurn);
  EXPANDED.set(entry, expanded);
  return expanded;
}

function expandEntry(
  entry: ThreadEntry,
  previous: TriggerEntry | undefined,
  convertTurn: (turn: FleetTurn) => ThreadMessageLike,
): FleetThreadEntry[] {
  if (entry.kind !== ENTRY_KIND.SINGLE || !hasReplyRow(entry.turn)) return [entry];
  const { turn } = entry;
  // Compared on what `convertTurn` renders, never on a list of the fields it
  // reads: a field it starts reading is compared from that day on.
  const trigger = previous !== undefined && sameValues(convertTurn(previous.turn), convertTurn(turn))
    ? previous
    : { kind: SPLIT.TRIGGER, key: entry.key, turn };
  // The active run owns the reply. This send only needs a delivery receipt.
  if (turn.status === AGENTSFLEET_TURN_STATUS.FOLDED) return [trigger];
  return [
    trigger,
    {
      kind: SPLIT.REPLY,
      key: `${entry.key}${REPLY_ID_SUFFIX}`,
      requestActor: turn.actor,
      turn: {
        ...turn,
        id: `${turn.id}${REPLY_ID_SUFFIX}`,
        role: "assistant",
        actor: "fleet",
        text: turn.reply,
      },
    },
  ];
}

/** Whether two converted messages hold the same values: dates by instant,
 * arrays and objects by their entries, anything else by `Object.is`. */
export function sameValues(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (a instanceof Date || b instanceof Date) {
    return a instanceof Date && b instanceof Date && a.getTime() === b.getTime();
  }
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  const left = Object.entries(a);
  const right = new Map(Object.entries(b));
  return left.length === right.size && left.every(([key, value]) => right.has(key) && sameValues(value, right.get(key)));
}

// Reserve a reply row for operator turns so the wait state and streamed parts
// share a message. An acknowledged follow-up collapses to its trigger above.
// App turns get a reply row once the fleet produces work or restarts.
function hasReplyRow(turn: FleetTurn): boolean {
  if (turn.role === "assistant") return false;
  if (turn.role === "user") return true;
  return turn.runRestarted === true || turn.reply.trim().length > 0
    || (turn.reasoning?.length ?? 0) > 0
    || (turn.tools?.length ?? 0) > 0;
}

function withCustom(message: ThreadMessageLike, custom: Record<string, unknown>): ThreadMessageLike {
  return {
    ...message,
    metadata: {
      ...message.metadata,
      custom: {...message.metadata?.custom, ...custom},
    },
  };
}

// A group borrows the shape of its newest member — same role, so assistant-ui
// routes it the same way — and carries its members through the custom bag. The
// count and time span are derived from those members at render, not packed
// here, so there is one source of truth for them.
function groupMessage(
  members: FleetTurn[],
  key: string,
  convertTurn: (turn: FleetTurn) => ThreadMessageLike,
): ThreadMessageLike {
  // The newest member, typed non-undefined: `reduce` with no seed returns the
  // last element as a `FleetTurn`. The caller only builds a group from a
  // non-empty run, so the empty-array throw is unreachable — and, unlike an
  // index access, it is not a branch that would sit forever uncovered.
  const newest = members.reduce((_, turn) => turn);
  const base = convertTurn(newest);
  return {
    ...base,
    id: key,
    metadata: {
      ...base.metadata,
      custom: {
        ...base.metadata?.custom,
        [GROUP_META.MEMBERS]: members,
      },
    },
  };
}
