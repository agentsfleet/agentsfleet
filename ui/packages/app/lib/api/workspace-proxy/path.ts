// A workspace proxy is a route whitelist, never a general credentialed tunnel.

import { z } from "zod";
import { CHAT_BODY_LIMIT_BYTES } from "../body-limits";

export const PROXY_METHOD = {get: "GET", post: "POST", patch: "PATCH", delete: "DELETE"} as const;
const RESOURCE = {models: "models", fleets: "fleets"} as const;
const SUFFIX = {
  durableTasks: "durable_tasks",
  turns: "turns",
  schedules: "schedules",
  triggers: "triggers",
  access: "access",
  accessRestrictions: "access-restrictions",
  repositories: "repositories",
  memories: "memories",
} as const;
const PAGE = ["limit", "starting_after"] as const;
const uuid = z.uuidv7();
// GitHub owner/repository path segment: alphanumeric, dots, dashes, underscores, never dot-only.
const GITHUB_SEGMENT = /^(?!\.+$)[A-Za-z0-9_.-]{1,100}$/;
// A memory entry is named by its key, not an identifier. encodeURIComponent
// leaves '.' intact, so an empty or dot-only key would dot-normalize inside
// fetch and steer the minted token at another path.
const MEMORY_KEY = /^(?!\.*$)/;
/** `bodyless`: a POST action that takes no body, so the proxy forwards none and asks for no JSON media type. */
type MatchedRoute = {readonly query: readonly string[]; readonly bodyless?: boolean; readonly bodyLimit?: number};
const ORDINARY: MatchedRoute = {query: []};
const PAGED: MatchedRoute = {query: PAGE};
const MODELS: MatchedRoute = {query: [...PAGE, "purpose"]};
const GITHUB_REPOS: MatchedRoute = {query: ["workspace_id", "q", "cursor"]};
const GITHUB_BRANCHES: MatchedRoute = {query: ["workspace_id", "cursor"]};
// The fleet list alone also takes `name`: an addressed chat message finds the
// fleet it names through it. Every other list keeps the shared page keys.
const FLEET_LIST: MatchedRoute = {query: [...PAGE, "name"]};
const FLEET_CREATE: MatchedRoute = {query: [], bodyLimit: CHAT_BODY_LIMIT_BYTES};
// The lists beside a fleet's chat, read whole and updated one row at a time.
const LISTS: ReadonlyMap<string | undefined, MatchedRoute> = new Map([
  [SUFFIX.schedules, ORDINARY],
  [SUFFIX.triggers, ORDINARY],
  [SUFFIX.access, ORDINARY],
  [SUFFIX.repositories, ORDINARY],
  [SUFFIX.memories, PAGED],
]);
const CREATABLE: ReadonlySet<string | undefined> = new Set([SUFFIX.accessRestrictions, SUFFIX.repositories]);
const REMOVABLE: ReadonlySet<string | undefined> = new Set([SUFFIX.triggers, SUFFIX.accessRestrictions, SUFFIX.repositories]);

export function matchWorkspaceRoute(workspace: string, parts: readonly string[], method: string): MatchedRoute | undefined {
  if (!uuid.safeParse(workspace).success) return undefined;
  const [resource, id, child, member] = parts;
  if (resource === RESOURCE.models && parts.length === 1 && method === PROXY_METHOD.get) return MODELS;
  if (resource !== RESOURCE.fleets) return undefined;
  if (parts.length === 1) return method === PROXY_METHOD.get ? FLEET_LIST : method === PROXY_METHOD.post ? FLEET_CREATE : undefined;
  if (!uuid.safeParse(id).success) return undefined;
  if (parts.length === 2) return method === PROXY_METHOD.get || method === PROXY_METHOD.patch ? ORDINARY : undefined;
  if (parts.length === 3) {
    if (method === PROXY_METHOD.get) return LISTS.get(child);
    if (method === PROXY_METHOD.post && CREATABLE.has(child)) return ORDINARY;
    return undefined;
  }
  if (parts.length === 4) return fleetMember(child, member, method);
  if (parts.length === 7 && method === PROXY_METHOD.patch && child === SUFFIX.turns &&
      parts[4] === "artifacts" && parts[6] === "download" &&
      uuid.safeParse(member).success && uuid.safeParse(parts[5]).success) return ORDINARY;
  return undefined;
}

function fleetMember(child: string | undefined, member: string | undefined, method: string): MatchedRoute | undefined {
  if (child === SUFFIX.memories) return method === PROXY_METHOD.delete && MEMORY_KEY.test(String(member)) ? ORDINARY : undefined;
  if (!uuid.safeParse(member).success) return undefined;
  // Stop: a turn's status PATCH (`FleetRoute::Turn`); a task's state or statements.
  if ((child === SUFFIX.turns || child === SUFFIX.durableTasks) && method === PROXY_METHOD.patch) return ORDINARY;
  if (child === SUFFIX.repositories && (method === PROXY_METHOD.patch || method === PROXY_METHOD.delete)) return ORDINARY;
  if (child === SUFFIX.schedules && [PROXY_METHOD.get, PROXY_METHOD.patch, PROXY_METHOD.delete].some((allowed) => allowed === method)) return ORDINARY;
  return REMOVABLE.has(child) && method === PROXY_METHOD.delete ? ORDINARY : undefined;
}

/** Whitelist for org-scoped GitHub discovery reads through `/live/v1/tenants/me/connectors/github/*`. */
export function matchTenantGithubRoute(parts: readonly string[], method: string): MatchedRoute | undefined {
  if (method !== PROXY_METHOD.get) return undefined;
  if (parts.length === 1 && parts[0] === SUFFIX.repositories) return GITHUB_REPOS;
  if (
    parts.length === 4 &&
    parts[0] === SUFFIX.repositories &&
    parts[3] === "branches" &&
    GITHUB_SEGMENT.test(String(parts[1])) &&
    GITHUB_SEGMENT.test(String(parts[2]))
  ) {
    return GITHUB_BRANCHES;
  }
  return undefined;
}
