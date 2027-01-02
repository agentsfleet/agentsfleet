import type { TurnRow } from "@/lib/api/turns";
import { CONTINUATION_ACTOR_PREFIX, isGateContinuationActor } from "./turn-payload";
import { QUESTION_STATUS, TURN_STATUS } from "./turn-summary";

// A continuation can both answer one question and end by asking the next.
export type GateLinks = { questionKey?: string; answerToKey?: string };

/** Only the daemon's gate continuation identifies a reply. A plain resume
 * or a message containing an apparent answer carries no such evidence. */
export function gateLinks(row: TurnRow): GateLinks {
  const links: GateLinks = {};
  if (row.status === TURN_STATUS.WAITING && !row.failure_label) links.questionKey = key(row, row.turn_id);
  const parent = row.resumes_turn_id;
  if (parent && parent !== row.turn_id && row.event_type === "continuation"
      && isGateContinuationActor(row.actor) && row.actor === CONTINUATION_ACTOR_PREFIX + parent) {
    links.answerToKey = key(row, parent);
  }
  return links;
}

export function answeredQuestions(links: readonly GateLinks[]): ReadonlySet<string> {
  const answered = new Set<string>();
  for (const link of links) if (link.answerToKey) answered.add(link.answerToKey);
  return answered;
}

/** A page can omit the continuation. Only a pending approval requests action. */
export function historyStatus(row: TurnRow, answered?: ReadonlySet<string>): string {
  if (row.status !== TURN_STATUS.WAITING) return row.status;
  const {questionKey} = gateLinks(row);
  return questionKey && answered?.has(questionKey) ? QUESTION_STATUS.ANSWERED : QUESTION_STATUS.REQUESTED;
}

function key(row: TurnRow, turnId: string): string {
  return JSON.stringify([row.workspace_id, row.fleet_id, row.durable_task_id ?? null, turnId]);
}
