// Per-fleet checkout repository configuration commands — Effect-shaped.
//
// agentsfleet fleet repos list   --fleet <id>
// agentsfleet fleet repos add    <repository> --fleet <id> [--provider github|gitlab] [--base <branch>]
// agentsfleet fleet repos update <repository_id> --fleet <id> [--base <branch> | --clear-base]
// agentsfleet fleet repos remove <repository_id> --fleet <id>

import { Effect } from "effect";
import { ValidationError } from "../../errors/index.ts";
import { AGE_KEY, EMPTY_CELL } from "../../output/index.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import {
  requireValidId,
  requireValue,
  requireWorkspaceId,
  resolveAuthToken,
} from "../workspace/guards.ts";
import {
  wsFleetRepositoriesPath,
  wsFleetRepositoryPath,
} from "../../lib/api-paths.ts";

export const REPOSITORY_PROVIDERS = ["github", "gitlab"] as const;
export type RepositoryProvider = (typeof REPOSITORY_PROVIDERS)[number];

const FIELD_FLEET_ID = "fleet_id" as const;
const REPOSITORY_ID_FIELD = "id" as const;

interface FleetRepositoryRow {
  readonly id?: string;
  readonly provider?: string;
  readonly repository?: string;
  readonly base_branch?: string | null;
  readonly created_at?: string | null;
}

interface FleetRepositoriesResponse {
  readonly items?: ReadonlyArray<FleetRepositoryRow>;
}

const REPOS_SPEC = {
  name: { key: "repository", label: "REPOSITORY" },
  id: { key: REPOSITORY_ID_FIELD },
  domain: [
    { key: "provider", label: "PROVIDER" },
    { key: "base_branch", label: "BASE_BRANCH" },
  ],
} as const;

const NO_REPOS = "no checkout repositories configured" as const;
const REPOS_LISTED = "Fleet repositories" as const;
const FLEET_REQUIRED = "--fleet <id> is required" as const;
const REPOSITORY_REQUIRED = "<repository> is required (e.g. owner/name)" as const;
const REPOSITORY_ID_REQUIRED = "<repository_id> is required" as const;
const REPOS_LIST_USAGE = "usage: agentsfleet fleet repos list --fleet <id>" as const;
const REPOS_ADD_USAGE =
  "usage: agentsfleet fleet repos add <repository> --fleet <id> [--provider github|gitlab] [--base <branch>]" as const;
const REPOS_UPDATE_USAGE =
  "usage: agentsfleet fleet repos update <repository_id> --fleet <id> (--base <branch> | --clear-base)" as const;
const REPOS_REMOVE_USAGE =
  "usage: agentsfleet fleet repos remove <repository_id> --fleet <id>" as const;

export const reposListEffectFromArgs = Effect.fn("repos.list")(function* (
  fleetIdFlag: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(fleetIdFlag, FLEET_REQUIRED, REPOS_LIST_USAGE);
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, REPOS_LIST_USAGE);

  const res = yield* http.request<FleetRepositoriesResponse>({
    path: wsFleetRepositoriesPath(workspaceId, fleetId),
    token,
  });

  const items = res.items ?? [];
  if (output.format !== OUTPUT_FORMAT.text) {
    yield* output.success(REPOS_LISTED, { ...res });
    return;
  }
  if (items.length === 0) {
    yield* output.info(NO_REPOS);
    return;
  }
  yield* output.printEntityTable(
    REPOS_SPEC,
    items.map((row) => ({
      repository: row.repository ?? "",
      provider: row.provider ?? "",
      base_branch: row.base_branch ?? EMPTY_CELL,
      id: row.id ?? "",
      [AGE_KEY]: row.created_at,
    })),
  );
});

export const reposAddEffectFromArgs = Effect.fn("repos.add")(function* (
  fleetIdFlag: string | undefined,
  repositoryPositional: string | undefined,
  providerFlag: RepositoryProvider | undefined,
  baseBranchFlag: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(fleetIdFlag, FLEET_REQUIRED, REPOS_ADD_USAGE);
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, REPOS_ADD_USAGE);
  const repository = yield* requireValue(
    repositoryPositional,
    REPOSITORY_REQUIRED,
    REPOS_ADD_USAGE,
  );
  const provider = providerFlag ?? "github";
  const body: Record<string, unknown> = { provider, repository };
  if (baseBranchFlag !== undefined) {
    body.base_branch = baseBranchFlag;
  }

  const created = yield* http.request<FleetRepositoryRow>({
    path: wsFleetRepositoriesPath(workspaceId, fleetId),
    method: HTTP_METHOD.post,
    body,
    token,
  });

  yield* output.success(`Repository ${repository} configured (${created.id ?? ""}).`, { ...created });
});

export const reposUpdateEffectFromArgs = Effect.fn("repos.update")(function* (
  fleetIdFlag: string | undefined,
  repositoryIdPositional: string | undefined,
  baseBranchFlag: string | undefined,
  clearBaseFlag: boolean,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(fleetIdFlag, FLEET_REQUIRED, REPOS_UPDATE_USAGE);
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, REPOS_UPDATE_USAGE);
  const repositoryIdRaw = yield* requireValue(
    repositoryIdPositional,
    REPOSITORY_ID_REQUIRED,
    REPOS_UPDATE_USAGE,
  );
  const repositoryId = yield* requireValidId(
    repositoryIdRaw,
    REPOSITORY_ID_FIELD,
    REPOS_UPDATE_USAGE,
  );
  if (clearBaseFlag && baseBranchFlag !== undefined) {
    return yield* Effect.fail(
      new ValidationError({
        detail: "pass either --base <branch> or --clear-base, not both",
        suggestion: REPOS_UPDATE_USAGE,
      }),
    );
  }
  if (!clearBaseFlag && baseBranchFlag === undefined) {
    return yield* Effect.fail(
      new ValidationError({
        detail: "pass --base <branch> or --clear-base",
        suggestion: REPOS_UPDATE_USAGE,
      }),
    );
  }
  const updated = yield* http.request<FleetRepositoryRow>({
    path: wsFleetRepositoryPath(workspaceId, fleetId, repositoryId),
    method: HTTP_METHOD.patch,
    body: { base_branch: clearBaseFlag ? null : baseBranchFlag },
    token,
  });

  const label = updated.base_branch ?? "repository default";
  yield* output.success(`Repository ${repositoryId} base branch set to ${label}.`, { ...updated });
});

export const reposRemoveEffectFromArgs = Effect.fn("repos.remove")(function* (
  fleetIdFlag: string | undefined,
  repositoryIdPositional: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(fleetIdFlag, FLEET_REQUIRED, REPOS_REMOVE_USAGE);
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, REPOS_REMOVE_USAGE);
  const repositoryIdRaw = yield* requireValue(
    repositoryIdPositional,
    REPOSITORY_ID_REQUIRED,
    REPOS_REMOVE_USAGE,
  );
  const repositoryId = yield* requireValidId(
    repositoryIdRaw,
    REPOSITORY_ID_FIELD,
    REPOS_REMOVE_USAGE,
  );

  yield* http.request<unknown>({
    path: wsFleetRepositoryPath(workspaceId, fleetId, repositoryId),
    method: HTTP_METHOD.delete,
    token,
  });

  yield* output.success(`Repository ${repositoryId} removed.`, { deleted: true, id: repositoryId });
});
