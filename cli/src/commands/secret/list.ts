// `agentsfleet secrets list` — the workspace vault's index.
//
// Both output registers project vault metadata. The table shows names, kinds
// and ages, and JSON includes the endpoint and access metadata when present.

import { Effect } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { wsSecretsPath } from "../../lib/api-paths.ts";
import type { CliError } from "../../errors/index.ts";
import { AGE_KEY, EMPTY_CELL } from "../../output/index.ts";

/** One vault row. `kind` says whether the value is a provider credential or a
 *  custom object; the daemon has always sent it and the list never read it. */
interface SecretRow {
  readonly name?: string;
  readonly created_at?: string | number | null;
  readonly kind?: string | null;
  readonly provider?: string;
  readonly base_url?: string;
  readonly host?: string;
  readonly shape?: string;
  readonly restricted_fleets?: ReadonlyArray<{ readonly id: string; readonly name: string }>;
}

interface SecretsListResponse {
  readonly secrets?: ReadonlyArray<SecretRow>;
}

const FIELD_NAME = "name" as const;
const FIELD_KIND = "kind" as const;
const FIELD_HOST = "host" as const;
const SECRETS_LISTED = "Workspace secrets" as const;
const EMPTY_VAULT =
  "No secrets stored. Create one with: agentsfleet secrets create <name> --data=@- (pipe JSON on stdin)" as const;

export const secretListEffect: Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output | Workspaces
> = Effect.gen(function* () {
  const output = yield* Output;
  const http = yield* HttpClient;

  const wsId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const res = yield* http.request<SecretsListResponse>({
    path: wsSecretsPath(wsId),
    token,
  });

  if (output.format !== OUTPUT_FORMAT.text) {
    yield* output.success(SECRETS_LISTED, {
      secrets: res.secrets?.map(({name, created_at, kind, provider, base_url, host, shape, restricted_fleets}) => ({
        name, created_at, kind, provider, base_url, host, shape,
        restricted_fleets: restricted_fleets?.map(({id, name}) => ({id, name})),
      })),
    });
    return;
  }
  const secrets = res.secrets ?? [];
  if (secrets.length === 0) {
    yield* output.info(EMPTY_VAULT);
    return;
  }
  yield* output.printEntityTable(
    {
      name: { key: FIELD_NAME, label: "NAME" },
      domain: [
        { key: FIELD_KIND, label: "KIND" },
        { key: FIELD_HOST, label: "HOST" },
      ],
    },
    secrets.map((row) => ({
      name: row.name ?? "",
      kind: row.kind ?? EMPTY_CELL,
      host: row.host ?? EMPTY_CELL,
      [AGE_KEY]: row.created_at,
    })),
  );
});
