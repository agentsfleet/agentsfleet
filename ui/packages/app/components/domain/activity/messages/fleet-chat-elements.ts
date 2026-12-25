import type { TurnUpload } from "@/lib/api/message-files";
import type { MessageState } from "@assistant-ui/react";
import type { SaveNotice } from "@/lib/turns/save-activity";

export const CHAT_ELEMENT = {
  OPERATOR: "operator-turn",
  REPLY: "reply-turn",
  INTEGRATION: "integration-event",
  WAKEUP: "scheduled-wakeup",
  APPROVAL: "approval-event",
  GROUP: "activity-group",
  SAVE_NOTICE: "save-notice",
  DEFAULT: "default-activity",
} as const;

export type ActivityDetails =
  | {kind: "none"}
  | {kind: "message"; text: string}
  | {kind: "report"; text: string; json: string}
  | {kind: "payload"; json: string};

export type ActivityElementData = {
  turnId: string;
  actor: string;
  status: string;
  createdAt: Date;
  headline: string;
  title?: string;
  outcome: string | undefined;
  failed: boolean;
  details: ActivityDetails;
  source: {href: string; label: string; repositoryReference: boolean} | null;
};

/** Payloads are selected by adapters; rows never interpret turn metadata. */
export type FleetChatElementData = {
  "operator-turn": {turnId: string; actor: string; fleetSender?: string; uploads: readonly TurnUpload[]; text: string; createdAt: Date; optimistic: boolean; receipt?: string};
  "reply-turn": {message: MessageState; status: string};
  "integration-event": ActivityElementData;
  "scheduled-wakeup": ActivityElementData;
  "approval-event": ActivityElementData;
  "activity-group": {members: readonly [ActivityElement, ...ActivityElement[]]};
  "save-notice": SaveNotice;
  "default-activity": ActivityElementData & {notice: string | null};
};

export type ChatElementKind = keyof FleetChatElementData;
export type FleetChatElement<K extends ChatElementKind = ChatElementKind> = {
  [P in K]: {kind: P; data: FleetChatElementData[P]}
}[K];
export type ActivityElement = FleetChatElement<"integration-event" | "scheduled-wakeup" | "approval-event">;
