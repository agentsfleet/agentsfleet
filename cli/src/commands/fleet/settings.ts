// `agentsfleet fleet model use` and `fleet network use` — what a person changes
// about a fleet after it starts. Each is one PATCH under the tag the read
// before it answered, and prints what the daemon then holds. Only a signed-in
// person may open a fleet's network; the daemon refuses an API key.

import type { CliConfig } from "../../services/config.ts";
import type { Credentials } from "../../services/credentials.ts";
import type { Workspaces } from "../../services/workspaces.ts";
import { Effect } from "effect";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { ValidationError, type CliError } from "../../errors/index.ts";
import { HEADER_IF_MATCH, wsFleetPath } from "../../lib/api-paths.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output } from "../../services/output.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { decodeFleet, HTTP_EGRESS, OUTPUT_MODES, OUTPUT_PROVIDERS, writesJson, type Fleet, type OutputMode, type OutputProvider } from "./read.ts";
import { resolveSteerTarget } from "./steer-target.ts";

/** The mode word `fleet network use` takes, and the `http_egress` each one sends. */
export const NETWORK_MODE = Object.freeze({ allowAll: "allow-all", private: "private" } as const);
export const NETWORK_MODES = [NETWORK_MODE.allowAll, NETWORK_MODE.private] as const;
export type NetworkMode = (typeof NETWORK_MODES)[number];

export interface NetworkChoice {
  readonly mode: NetworkMode;
  /** Undefined leaves the fleet's package registries as they are. */
  readonly packages: boolean | undefined;
}

type FleetServices = CliConfig | Credentials | HttpClient | Output | Workspaces;
type FleetChange = Readonly<Record<string, unknown>>;

const MODEL_USAGE = "usage: agentsfleet fleet model use <fleet_id|@name> <model_ref>" as const;

export const fleetModelUseEffect = (
  fleetArgument: string,
  modelRef: string,
): Effect.Effect<void, CliError, FleetServices> =>
  modelRef.trim().length === 0
    ? Effect.fail(new ValidationError({ detail: "a model reference is required", suggestion: MODEL_USAGE }))
    : patchFleet(fleetArgument, { model_ref: modelRef },
      (fleet) => `Fleet ${fleet.name} now runs on ${fleet.model_ref}; its next run uses it.`);

export const fleetNetworkUseEffect = (
  fleetArgument: string,
  choice: NetworkChoice,
): Effect.Effect<void, CliError, FleetServices> =>
  patchFleet(fleetArgument, {
    http_egress: choice.mode === NETWORK_MODE.allowAll ? HTTP_EGRESS.public : HTTP_EGRESS.restricted,
    ...(choice.packages === undefined ? {} : { package_domains: choice.packages }),
  }, (fleet) => fleet.http_egress === HTTP_EGRESS.public
    ? `Fleet ${fleet.name} can reach any public site, including package registries.`
    : `Fleet ${fleet.name} uses private access. Package downloads are ${fleet.package_domains ? "allowed" : "blocked"}.`);

export { OUTPUT_MODES, OUTPUT_PROVIDERS };

export interface OutputChoice {
  readonly provider: OutputProvider;
  readonly address: string;
  readonly mode: OutputMode | undefined;
}

const OUTPUT_USAGE = "usage: agentsfleet fleet output set <fleet_id|@name> <provider> <address> [--mode always|quiet_ok]" as const;

export const fleetOutputSetEffect = (
  fleetArgument: string,
  choice: OutputChoice,
): Effect.Effect<void, CliError, FleetServices> => {
  const address = choice.address.trim();
  return address.length === 0
    ? Effect.fail(new ValidationError({ detail: "an output address is required", suggestion: OUTPUT_USAGE }))
    : patchFleet(fleetArgument, {
      output_provider: choice.provider,
      output_address: address,
      ...(choice.mode === undefined ? {} : { output_mode: choice.mode }),
    }, (fleet) => `Fleet ${fleet.name} now reports proactive turns to ${choice.provider}:${address} (${fleet.output_mode ?? "always"}).`);
};

export const fleetOutputClearEffect = (
  fleetArgument: string,
): Effect.Effect<void, CliError, FleetServices> =>
  patchFleet(fleetArgument, {
    output_provider: null,
    output_address: null,
    output_mode: null,
  }, (fleet) => `Fleet ${fleet.name} now reports proactive turns in chat only.`);

const patchFleet = (
  fleetArgument: string,
  change: FleetChange,
  line: (fleet: Fleet) => string,
): Effect.Effect<void, CliError, FleetServices> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const wsId = yield* requireWorkspaceId;
    const token = yield* resolveAuthToken;
    const path = wsFleetPath(wsId, yield* resolveSteerTarget(wsId, fleetArgument, token));
    const observed = yield* http.request<unknown>({ path, token }).pipe(Effect.flatMap(decodeFleet));
    const body = yield* http.request<unknown>({
      path, method: HTTP_METHOD.patch, token, headers: { [HEADER_IF_MATCH]: observed.etag }, body: change,
    });
    const fleet = yield* decodeFleet(body);
    yield* writesJson(output) ? output.printJson(body) : output.success(line(fleet));
  });
