// What the browser asks of one fleet, through the same-origin `/live` proxy:
// create it from a first message, change one field, and read and update the
// lists beside its chat. Every call takes its caller's signal and names the
// exact body the daemon's Interfaces declare.

import { z } from "zod";
import { Instant } from "./decode";
import { fleetPath } from "./fleet-paths";
import {
  AccessEntrySchema,
  AccessRestrictionSchema,
  FleetDetailSchema,
  FleetRepositorySchema,
  TriggerSchema,
  type FleetAccessEntry,
  type FleetAccessRestriction,
  type FleetRepository,
  type FleetTrigger,
  type HttpEgress,
  type NativeFleetDetail,
} from "./fleet-detail";
import { liveRequest, RequestFailed, REQUEST_METHOD, transientRetryDelayMs, waitForRetry } from "./live-request";
import { walkList, type ListPage } from "./list-walk";
import { QUERY_STARTING_AFTER } from "./paging";
import { SchedulePageSchema, type Schedule } from "./schedule-types";
import { directFilesFetch, directRawFetch, readProblemFields } from "@/lib/auth/browser-api";
import { refusalSentence } from "./refusal";
import { buildMultipartRequest, DIRECT_FILES_UNAVAILABLE } from "./message-files";
import { directFleetsPath } from "./fleets-types";

/** The memory category every run's prompt carries: what a fleet pinned. */
export const PINNED_CATEGORY = "core";

export type InitialFleetRepository = {
  provider: string;
  repository: string;
  base_branch?: string | null;
};
export type CreateFleet = {
  message: string;
  operation_id: string;
  model_ref?: string;
  repositories?: readonly InitialFleetRepository[];
  files?: readonly File[];
};
export type CreatedFleet = {fleetId: string; turnId: string; replayed: boolean};
export type FleetChange = {name: string} | {model_ref: string} | {http_egress: HttpEgress} | {package_domains: boolean};
export type PinnedMemory = z.infer<typeof MemoryEntrySchema>;
export type CreateRestriction = {namespace?: string; name: string};
export type GithubRepository = z.infer<typeof GithubRepositorySchema>;
export type GithubRepositoriesPage = z.infer<typeof GithubRepositoriesSchema>;
export type GithubBranchesPage = z.infer<typeof GithubBranchesSchema>;

// The answer names a whole fleet; the page reads that fleet itself, so only
// its id is held here and a field the page does not need cannot fail a create.
const CreatedSchema = z.object({fleet: z.object({id: z.uuidv7()}), accepted: z.object({turn_id: z.uuidv7()}), replayed: z.boolean()});
const TriggersSchema = z.object({items: z.array(TriggerSchema)});
const AccessSchema = z.object({items: z.array(AccessEntrySchema)});
const RepositoriesSchema = z.object({items: z.array(FleetRepositorySchema)});
const GithubRepositorySchema = z.object({
  full_name: z.string().min(1),
  default_branch: z.string().min(1),
  private: z.boolean(),
});
const GithubRepositoriesSchema = z.object({
  connected: z.boolean(),
  items: z.array(GithubRepositorySchema),
  next_cursor: z.string().nullable(),
});
const GithubBranchSchema = z.object({
  name: z.string().min(1),
});
const GithubBranchesSchema = z.object({
  default_branch: z.string().nullable(),
  items: z.array(GithubBranchSchema).transform((rows) => rows.map((row) => row.name)),
  next_cursor: z.string().nullable(),
});
const MemoryEntrySchema = z.object({key: z.string(), content: z.string(), category: z.string(), updated_at: Instant,
  visibility: z.enum(["fleet", "workspace"]), writer_fleet_id: z.string()});
const MemoryPageSchema = z.object({items: z.array(MemoryEntrySchema), total: z.number().int().nonnegative().nullable(), next_cursor: z.string().nullable()});

/** `POST W/fleets`: the fleet and its first turn, in one call; a repeat of one operation answers the same fleet. */
export async function createFleet(workspace: string, body: CreateFleet, signal: AbortSignal): Promise<CreatedFleet> {
  const {files, ...request} = body;
  const path = directFleetsPath(workspace);
  const created = files?.length
    ? await createWithFiles(path, request, files, signal)
    : await createWithText(path, request, signal);
  return {fleetId: created.fleet.id, turnId: created.accepted.turn_id, replayed: created.replayed};
}

async function createWithText(path: string, request: Omit<CreateFleet, "files">, signal: AbortSignal) {
  const serialized = JSON.stringify(request);
  const direct = await sendDirectCreate(
    () => directRawFetch(path, {method: REQUEST_METHOD.post, body: serialized, signal, cache: "no-store", redirect: "error"}),
    signal,
  );
  if (direct !== null) return direct;
  return liveRequest({path: `/live${path}`, method: REQUEST_METHOD.post, body: request}, CreatedSchema, signal);
}

async function createWithFiles(path: string, request: Omit<CreateFleet, "files">, files: readonly File[], signal: AbortSignal) {
  const direct = await sendDirectCreate(
    () => directFilesFetch(path, {method: REQUEST_METHOD.post, body: buildMultipartRequest(request, files), signal, redirect: "error"}),
    signal,
  );
  if (direct !== null) return direct;
  if (signal.aborted) throw new DOMException("The operation was aborted.", "AbortError");
  throw new RequestFailed(DIRECT_FILES_UNAVAILABLE, 400);
}

async function sendDirectCreate(send: () => Promise<Response | null>, signal: AbortSignal) {
  for (let attempt = 0; ; attempt += 1) {
    const response = await send();
    if (!response) return null;
    if (!response.ok) {
      const problem = readProblemFields(await response.json().catch(() => null));
      const delayMs = attempt === 0 ? transientRetryDelayMs(response, problem.error_code) : null;
      if (delayMs !== null) {
        await waitForRetry(delayMs, signal);
        continue;
      }
      throw new RequestFailed(
        refusalSentence(problem) ?? `Could not create the fleet (HTTP ${response.status}).`,
        response.status,
        {code: problem.error_code},
      );
    }
    const parsed = CreatedSchema.safeParse(await response.json().catch(() => null));
    if (!parsed.success) throw new RequestFailed("We couldn’t load this response. Please try again shortly.", 502, {cause: parsed.error});
    return parsed.data;
  }
}

/** `PATCH F` with the version the caller read; the answer is the fleet as it now stands. */
export function changeFleet(workspace: string, fleet: string, etag: string, change: FleetChange, signal: AbortSignal): Promise<NativeFleetDetail> {
  return liveRequest({path: livePath(workspace, fleet), method: REQUEST_METHOD.patch, headers: {"If-Match": etag}, body: change},
    FleetDetailSchema, signal);
}

export function readFleetDetail(workspace: string, fleet: string, signal: AbortSignal): Promise<NativeFleetDetail> {
  return liveRequest({path: livePath(workspace, fleet)}, FleetDetailSchema, signal);
}

export async function readSchedules(workspace: string, fleet: string, signal: AbortSignal): Promise<Schedule[]> {
  return readEvery("schedule list", livePath(workspace, fleet, "schedules"), SchedulePageSchema, signal);
}

export async function readTriggers(workspace: string, fleet: string, signal: AbortSignal): Promise<FleetTrigger[]> {
  return (await liveRequest({path: livePath(workspace, fleet, "triggers")}, TriggersSchema, signal)).items;
}

export async function readAccess(workspace: string, fleet: string, signal: AbortSignal): Promise<FleetAccessEntry[]> {
  return (await liveRequest({path: livePath(workspace, fleet, "access")}, AccessSchema, signal)).items;
}

export async function restrictAccess(workspace: string, fleet: string, body: CreateRestriction, signal: AbortSignal): Promise<FleetAccessRestriction> {
  return liveRequest({path: livePath(workspace, fleet, "access-restrictions"), method: REQUEST_METHOD.post, body}, AccessRestrictionSchema, signal);
}

export async function allowAccess(workspace: string, fleet: string, restrictionId: string, signal: AbortSignal): Promise<void> {
  await liveRequest({path: livePath(workspace, fleet, "access-restrictions", restrictionId), method: REQUEST_METHOD.delete}, z.null(), signal);
}

export async function readRepositories(workspace: string, fleet: string, signal: AbortSignal): Promise<FleetRepository[]> {
  return (await liveRequest({path: livePath(workspace, fleet, "repositories")}, RepositoriesSchema, signal)).items;
}

export function addRepository(
  workspace: string,
  fleet: string,
  body: InitialFleetRepository,
  signal: AbortSignal,
): Promise<FleetRepository> {
  return liveRequest(
    {path: livePath(workspace, fleet, "repositories"), method: REQUEST_METHOD.post, body},
    FleetRepositorySchema,
    signal,
  );
}

export function updateRepository(
  workspace: string,
  fleet: string,
  id: string,
  body: {base_branch: string | null},
  signal: AbortSignal,
): Promise<FleetRepository> {
  return liveRequest(
    {path: livePath(workspace, fleet, "repositories", id), method: REQUEST_METHOD.patch, body},
    FleetRepositorySchema,
    signal,
  );
}

export async function removeRepository(workspace: string, fleet: string, id: string, signal: AbortSignal): Promise<void> {
  await liveRequest({path: livePath(workspace, fleet, "repositories", id), method: REQUEST_METHOD.delete}, z.null(), signal);
}

export function listGithubRepositories(
  workspace: string,
  options: {query?: string; cursor?: string},
  signal: AbortSignal,
): Promise<GithubRepositoriesPage> {
  const params = new URLSearchParams({workspace_id: workspace});
  if (options.query) params.set("q", options.query);
  if (options.cursor) params.set("cursor", options.cursor);
  return liveRequest(
    {path: `/live/v1/tenants/me/apps/github/repositories?${params}`},
    GithubRepositoriesSchema,
    signal,
  );
}

export function listGithubBranches(
  workspace: string,
  owner: string,
  name: string,
  cursor: string | undefined,
  signal: AbortSignal,
): Promise<GithubBranchesPage> {
  const params = new URLSearchParams({workspace_id: workspace});
  if (cursor) params.set("cursor", cursor);
  const path = `/live/v1/tenants/me/apps/github/repositories/${encodeURIComponent(owner)}/${encodeURIComponent(name)}/branches?${params}`;
  return liveRequest({path}, GithubBranchesSchema, signal);
}

/** The fleet's own `core` entries: other categories and other fleets' shared entries are never pinned for it. */
export async function readPinnedMemory(workspace: string, fleet: string, signal: AbortSignal): Promise<PinnedMemory[]> {
  const items = await readEvery("memory list", livePath(workspace, fleet, "memories"), MemoryPageSchema, signal, {category: PINNED_CATEGORY});
  return items.filter(entry => entry.category === PINNED_CATEGORY && entry.writer_fleet_id === fleet);
}

export async function removeTrigger(workspace: string, fleet: string, id: string, signal: AbortSignal): Promise<void> {
  await liveRequest({path: livePath(workspace, fleet, "triggers", id), method: REQUEST_METHOD.delete}, z.null(), signal);
}

export async function forgetPinnedMemory(workspace: string, fleet: string, key: string, signal: AbortSignal): Promise<void> {
  await liveRequest({path: livePath(workspace, fleet, "memories", key), method: REQUEST_METHOD.delete}, z.null(), signal);
}

async function readEvery<T>(
  what: string, path: string, schema: z.ZodType<ListPage<T>>, signal: AbortSignal, filters?: Record<string, string>,
): Promise<T[]> {
  const {items} = await walkList(what, cursor => {
    const params = new URLSearchParams(filters);
    if (cursor !== null) params.set(QUERY_STARTING_AFTER, cursor);
    const query = params.toString();
    return liveRequest({path: query ? `${path}?${query}` : path}, schema, signal);
  });
  return items;
}

function livePath(workspace: string, fleet: string, ...rest: string[]): string {
  return [`/live${fleetPath(workspace, fleet)}`, ...rest.map(encodeURIComponent)].join("/");
}
