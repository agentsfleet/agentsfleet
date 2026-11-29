import {
  listFleetMessages,
  type ThreadPage,
} from "@/lib/api/turns";
import { listWorkspaceMembers, type WorkspaceMember } from "@/lib/api/tenant-members";
import { request } from "@/lib/api/client";
import { collectWorkspaceModels, ModelsSchema, type WorkspaceModel } from "@/lib/api/workspace-models";

/** Turns the chat view opens with — one thread request, bodies included. */
export const CHAT_TURNS = 20;

/** Chat opens on the transcript; the approvals waiting on the fleet ride the
 * fleet detail the page already reads. */
export type ChatViewData = {
  thread: Promise<ThreadPage | null>;
  /** Who the thread can name. A failed read names no one, and every sender
   * falls back to its actor label. */
  members: Promise<WorkspaceMember[] | null>;
  models: Promise<WorkspaceModel[] | null>;
};

export function startChatData(args: {workspaceId: string; fleetId: string; token: string}): ChatViewData {
  return {
    thread: listFleetMessages(args.workspaceId, args.fleetId, args.token, {limit: CHAT_TURNS}).catch(() => null),
    members: listWorkspaceMembers(args.workspaceId, args.token).catch(() => null),
    models: readWorkspaceModels(args.workspaceId, args.token).catch(() => null),
  };
}

/** Every page of the workspace's models, at the deployment's page size. */
export async function readWorkspaceModels(workspaceId: string, token: string): Promise<WorkspaceModel[]> {
  const path = `/v1/workspaces/${encodeURIComponent(workspaceId)}/models`;
  return collectWorkspaceModels(async query =>
    ModelsSchema.parse(await request<unknown>(`${path}${query}`, {method: "GET"}, token)));
}
