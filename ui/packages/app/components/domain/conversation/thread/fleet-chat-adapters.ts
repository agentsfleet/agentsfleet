import { readFleetHandoff } from "@/lib/chat-address";
import type { AssistantState } from "@assistant-ui/react";
import { ACTOR, baseActorOf, turnLinkFrom, turnReferenceFrom, parsePayload, senderLabelFor, SENDER, steerMessageFrom } from "@/lib/turns/turn-summary";
import { CONTINUATION_ACTOR_PREFIX, CONTINUATION_HEADLINE, isGateContinuationActor, readTaskReport } from "@/lib/turns/turn-payload";
import { ACTIVITY_KIND, FLEET_ACTIVITY, readFleetActivity } from "@/lib/turns/fleet-activity";
import { SAVE_ACTIVITY } from "@/lib/turns/save-activity";
import { SAVE_NOTICE_RESUMED_META } from "@/lib/turns/turn-save-notices";
import { AGENTSFLEET_TURN_STATUS, FOLDED_OUTCOME } from "@/lib/streaming/fleet-stream-row";
import { turnOutcome, messageOutcome } from "@/components/domain/activity/messages/fleetFailureCopy";
import { hasOwnContent, readUploads, readActor, readCustomStatus, readGroupMembers, readRenderKind, readRequestJson, readText, type RecordedActivity } from "@/components/domain/activity/messages/fleetMessageReaders";
import { STATUS_AGENT_ERROR, STATUS_IN_FLIGHT, STATUS_OPTIMISTIC } from "@/components/domain/activity/messages/fleetMessageStatus";
import { GROUP_META, RENDER_KIND } from "./useFleetThreadEntries";
import { CHAT_ELEMENT, type ActivityDetails, type ActivityElement, type FleetChatElement } from "@/components/domain/activity/messages/fleet-chat-elements";

type MessageState = AssistantState["message"];

/** One ordered turn becomes presentation elements; this never performs work. */
export function fleetChatElements(message: MessageState): readonly FleetChatElement[] {
  if (message.metadata.custom[GROUP_META.MEMBERS] !== undefined) {
    const records = readGroupMembers(message);
    if (!records) return [defaultElement(message, "Some activity details couldn’t be loaded.")];
    const [first, ...rest] = records;
    return [{kind: CHAT_ELEMENT.GROUP, data: {members: [recordedActivityElement(first), ...rest.map(recordedActivityElement)]}}];
  }
  const status = readCustomStatus(message);
  const saveNotice = saveNoticeElement(message, status);
  if (saveNotice) return [saveNotice];
  switch (message.role) {
    case "system": return [activityElement({
      turnId: message.id, actor: readActor(message), status, createdAt: message.createdAt,
      text: readText(message), payload: readRequestJson(message), outcome: messageOutcome(message),
      split: readRenderKind(message) === RENDER_KIND.TRIGGER,
    })];
    case "assistant": return [{kind: CHAT_ELEMENT.REPLY, data: {message, status}}];
    case "user": return operatorElements(message, status);
  }
}

function saveNoticeElement(message: MessageState, status: string): FleetChatElement<"save-notice"> | null {
  const resumed = message.metadata.custom[SAVE_NOTICE_RESUMED_META];
  const payload = readRequestJson(message);
  if (status !== FLEET_ACTIVITY.status || typeof resumed !== "boolean" || !payload) return null;
  const refusal = readFleetActivity(payload);
  return refusal?.kind === SAVE_ACTIVITY.refused ? {kind: CHAT_ELEMENT.SAVE_NOTICE, data: {refusal, resumed}} : null;
}

function defaultElement(message: MessageState, notice: string | null): FleetChatElement<"default-activity"> {
  return {kind: CHAT_ELEMENT.DEFAULT, data: {
    turnId: message.id, actor: readActor(message), status: readCustomStatus(message), createdAt: message.createdAt,
    headline: readText(message).trim() || "Activity update", outcome: messageOutcome(message) || undefined,
    failed: readCustomStatus(message) === STATUS_AGENT_ERROR, details: {kind: "none"}, source: null, notice,
  }};
}

function operatorElements(message: MessageState, status: string): FleetChatElement[] {
  const elements: FleetChatElement[] = [];
  if (hasOwnContent(message)) {
    const actor = readActor(message);
    const text = readText(message);
    const handoff = readFleetHandoff(baseActorOf(actor), text);
    elements.push({kind: CHAT_ELEMENT.OPERATOR, data: {
      turnId: message.id, actor, uploads: readUploads(message), text: handoff?.words ?? text, fleetSender: handoff?.name,
      createdAt: message.createdAt, optimistic: status === STATUS_OPTIMISTIC,
      receipt: status === AGENTSFLEET_TURN_STATUS.FOLDED ? FOLDED_OUTCOME : undefined,
    }});
  }
  if (readRenderKind(message) !== RENDER_KIND.TRIGGER) elements.push({kind: CHAT_ELEMENT.REPLY, data: {message, status}});
  return elements;
}

function recordedActivityElement(record: RecordedActivity): ActivityElement {
  const element = activityElement({turnId: record.id, actor: record.actor, status: record.status,
    createdAt: record.createdAt, text: record.text, payload: record.custom?.requestJson,
    outcome: turnOutcome(record), split: false});
  // The collapsed row must retain its source reference while its members are hidden.
  return {...element, data: {...element.data, headline: record.text, source: null, outcome: turnOutcome(record)}};
}

type ActivityInput = {
  turnId: string; actor: string; status: string; createdAt: Date; text: string;
  payload: string | null | undefined; outcome: string; split: boolean;
};

function activityElement(input: ActivityInput): ActivityElement {
  const recorded = input.status === FLEET_ACTIVITY.status;
  const activity = recorded && input.payload ? readFleetActivity(input.payload) : null;
  const schedule = senderLabelFor(input.actor) === SENDER.SCHEDULE;
  const approval = baseActorOf(input.actor) === ACTOR.GATE_BLOCKED || input.status === AGENTSFLEET_TURN_STATUS.GATE_BLOCKED;
  const link = recorded || schedule ? null : turnLinkFrom(input.payload);
  const reference = link ? turnReferenceFrom(input.payload) : null;
  const details = activityDetails(input.actor, recorded || schedule ? undefined : input.payload);
  const continuation = isGateContinuationActor(input.actor);
  const data = {
    turnId: input.turnId, actor: input.actor, status: input.status, createdAt: input.createdAt,
    title: continuation ? (details.kind === "message" ? "Response recorded" : CONTINUATION_HEADLINE) :
      schedule ? "Woke up on schedule" : activity?.kind === ACTIVITY_KIND.scheduleChanged && activity.change === "created" ? "Scheduled wake-up" : undefined,
    headline: continuation ? "" : activity?.kind === ACTIVITY_KIND.scheduleChanged && activity.change === "created"
      ? `${activity.message} · ${activity.description}` : activityHeadline(input.text, reference),
    outcome: input.status === STATUS_IN_FLIGHT || input.split || activity ? undefined : input.outcome,
    failed: input.status === STATUS_AGENT_ERROR,
    details,
    source: link ? {href: link, label: reference ?? "View source", repositoryReference: reference !== null} : null,
  };
  if (schedule) return {kind: CHAT_ELEMENT.WAKEUP, data};
  if (approval) return {kind: CHAT_ELEMENT.APPROVAL, data};
  return {kind: CHAT_ELEMENT.INTEGRATION, data};
}

function activityDetails(actor: string, payload: string | null | undefined): ActivityDetails {
  if (payload) {
    const report = readTaskReport(actor, payload);
    if (report) return {kind: "report", text: report.markdown, json: payload};
  }
  const record = parsePayload(payload);
  const gateResponse = typeof record?.asked_turn_id === "string" && actor === CONTINUATION_ACTOR_PREFIX + record.asked_turn_id;
  const message = actor.startsWith("slack:") || gateResponse ? steerMessageFrom(payload) : "";
  if (message) return {kind: "message", text: message};
  return payload && (!record || Object.keys(record).length > 0) ? {kind: "payload", json: payload} : {kind: "none"};
}

function activityHeadline(headline: string, reference: string | null): string {
  if (!reference) return headline;
  const index = headline.indexOf(reference);
  if (index < 0) return headline;
  const prefix = headline.slice(0, index).trimEnd();
  const suffix = headline.slice(index + reference.length).trimStart();
  if (suffix.startsWith("—")) return prefix ? `${prefix.endsWith("·") ? prefix : `${prefix} ·`} ${suffix.slice(1).trimStart()}` : suffix.slice(1).trimStart();
  if (!suffix && prefix.endsWith("·")) return prefix.slice(0, -1).trimEnd();
  return `${prefix}${suffix ? ` ${suffix}` : ""}`.trim();
}
