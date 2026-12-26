import { STATUS_TONES } from "../../output/format.ts";
import {RunnerAction, RunnerHistory} from "./runner-vocabulary.ts";
import { Clock, Effect } from "effect";
import {instantNanos} from "../../lib/instant.ts";
import { eventTime } from "../../lib/event-time.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";
import { ADMIN_RUNNERS_PATH, decodePlatform, invalidInput, platformInput, platformPath, platformQuery, platformRequest, platformResult, readPlatformFile } from "./common.ts";
import { RunnerDetailSchema, RunnerRegisteredSchema, RunnerHistoryPageSchema, RunnerLabelsSchema, RunnerRunsSchema, RunnerMutationSchema, RunnerPageSchema, RunnerPolicySchema, RunnerRotatedSchema } from "./runner-schema.ts";
import { withRunnerTokenFile } from "./token.ts";
import { nextPageCommand } from "../../lib/next-page.ts";
import { readLimitedPages } from "../../lib/every-page.ts";
import { PLATFORM_RUNNERS, type RunnerKind } from "./runner-kind.ts";
import { CLI_ERROR_TAG, ServerError } from "../../errors/index.ts";

export type RunnerPaging = {readonly limit?: number | undefined; readonly startingAfter?: string | undefined};
type RunnerRead = RunnerPaging & {readonly workspace?: string | undefined; readonly fleet?: string | undefined; readonly eventType?: string | undefined; readonly since?: string | undefined; readonly until?: string | undefined};
type RunnerEdit = {readonly policy?: string | undefined; readonly labels?: string | undefined};
/** What a runner that has never reported its engine prints as. */
const UNKNOWN_ENGINE = "unknown";
/** Who owns a host, as the operator's views name it. */
const owner = (tenant: string | null | undefined): string => tenant ?? "Platform";
const isOperator = (kind: RunnerKind): boolean => kind.path === ADMIN_RUNNERS_PATH;
/** The command group that owns a runner, as a person types it. */
const group = (kind: RunnerKind): string => isOperator(kind) ? "agentsfleet platform runners" : "agentsfleet runners";
const limitFlag = (limit: number | undefined): string | undefined => limit === undefined ? undefined : String(limit);
/** What a host fact no beat has read prints as. */
const NOT_REPORTED = "Not reported";
const BYTES_PER_GIGABYTE = 1e9;
const gigabyteFormat = new Intl.NumberFormat("en-US", {style: "unit", unit: "gigabyte", maximumFractionDigits: 1});
const processors = (count: number | undefined): string => count === undefined ? NOT_REPORTED : String(count);
const gigabytes = (bytes: number | undefined): string => bytes === undefined ? NOT_REPORTED : gigabyteFormat.format(bytes / BYTES_PER_GIGABYTE);

export const runnersList = Effect.fn("runners.list")(function* (kind: RunnerKind, options: RunnerPaging) {
  const page = yield* readLimitedPages(
    "runner",
    options.limit,
    options.startingAfter,
    (pageLimit, cursor) => {
      const path = kind.path + platformQuery({ limit: pageLimit, starting_after: cursor });
      return platformRequest({ path }).pipe(Effect.flatMap((body) => decodePlatform(RunnerPageSchema, body)));
    },
  );
  const output = yield* Output;
  if (output.format === OUTPUT_FORMAT.json || !output.stdoutIsTty) return yield* output.printJson(page);
  yield* output.printEntityTable({id: {key: "id"}, name: {key: "host_id", label: "RUNNER"}, domain: [
    {key: "liveness", label: "CONNECTION", tones: STATUS_TONES}, {key: "status", label: "STATE"},
    {key: "cordon", label: "AUTO CORDON"},
    ...(isOperator(kind) ? [{key: "owner", label: "OWNER"}] : []),
    {key: "engine", label: "ENGINE"},
    {key: "cpus", label: "CPUS"}, {key: "memory", label: "MEMORY"}, {key: "free_disk", label: "FREE DISK"},
  ], ageKey: null}, page.items.map(({id, host_id, status, liveness, tenant_id, cordon, host, achievable}) =>
    ({id, host_id, owner: owner(tenant_id), status, liveness, cordon: cordon?.reason ?? "None",
      engine: achievable?.engine ?? UNKNOWN_ENGINE,
      cpus: processors(host.cpu_count), memory: gigabytes(host.memory_bytes), free_disk: gigabytes(host.free_disk_bytes)})));
  if (page.next_cursor) yield* output.info(`Next page: ${nextPageCommand(`${group(kind)} list`, {
    "--limit": limitFlag(options.limit), "--starting-after": page.next_cursor,
  })}`);
});

export const runnerShow = Effect.fn("runners.show")(function* (kind: RunnerKind, id: string) {
  const runner = yield* decodePlatform(RunnerDetailSchema, yield* platformRequest({path: platformPath(kind.path, id)}));
  yield* platformResult(runner, runner.host_id, {
    ID: runner.id, ...(isOperator(kind) ? {Owner: owner(runner.tenant_id)} : {}),
    State: runner.status, Connection: runner.liveness, Engine: runner.achievable?.engine ?? UNKNOWN_ENGINE,
    "Isolation tier": runner.assigned_policy.sandbox_tier,
    "Network policy": runner.assigned_policy.network_policy, Workers: String(runner.assigned_policy.worker_count),
    CPUs: processors(runner.host.cpu_count), Memory: gigabytes(runner.host.memory_bytes),
    "Free disk": gigabytes(runner.host.free_disk_bytes),
    Labels: runner.labels.join(", ") || "None", "Last seen": runner.last_seen_at,
    Health: runner.degraded ? `Degraded: ${runner.degraded_reason ?? "unknown reason"}` : "Ready",
    "Active runs": String(runner.active_run_count), "Active fleets": String(runner.active_fleet_count),
    "Self-test": selftestStatus(runner),
    "Auto cordon": runner.cordon?.reason ?? "None",
    ...(runner.cordon ? {"Cordoned at": runner.cordon.cordoned_at,
      "Return rule": "30 seconds of continuous healthy heartbeats"} : {}),
  }, {State: STATUS_TONES, Connection: STATUS_TONES, Health: STATUS_TONES});
  if (runner.selftest) {
    const output = yield* Output;
    if (output.format === OUTPUT_FORMAT.text && output.stdoutIsTty) {
      for (const check of runner.selftest.checks) yield* output.info(`${check.ok ? "✓" : "✕"} ${check.name}: ${check.detail}`);
    }
  }
});

export const runnerHistory = Effect.fn("runners.history")(function* (id: string, kind: RunnerHistory, options: RunnerRead) {
  const now = yield* Clock.currentTimeMillis;
  const since = options.since === undefined ? undefined : eventTime(options.since, now, true);
  const until = options.until === undefined ? undefined : eventTime(options.until, now, false);
  if (since !== undefined && until !== undefined && Date.parse(since) > Date.parse(until)) {
    return yield* Effect.fail(invalidInput("--until must be at or after --since"));
  }
  const output = yield* Output;
  const fetchPage = <T extends {readonly items: ReadonlyArray<unknown>; readonly next_cursor?: string | null | undefined}>(
    schema: Parameters<typeof decodePlatform<T>>[0],
  ) =>
    readLimitedPages(
      kind,
      options.limit,
      options.startingAfter,
      (pageLimit, cursor) => {
        const query = platformQuery({limit: pageLimit, starting_after: cursor, workspace_id: options.workspace,
          fleet: options.fleet, event_type: options.eventType, since, until});
        return platformRequest({path: platformPath(ADMIN_RUNNERS_PATH, id, `/${kind}`) + query}).pipe(
          Effect.flatMap(body => decodePlatform(schema, body)),
        );
      },
    );
  // `since` is printed as the instant it named, so a duration does not slide.
  const next = (cursor: string) => output.info(`Next page: ${nextPageCommand(`${group(PLATFORM_RUNNERS)} ${kind} ${id}`, {
    "--workspace": options.workspace, "--fleet": options.fleet, "--event-type": options.eventType,
    "--since": since, "--until": until, "--limit": limitFlag(options.limit), "--starting-after": cursor,
  })}`);
  if (kind === RunnerHistory.History) {
    const page = yield* fetchPage(RunnerHistoryPageSchema);
    if (output.format === OUTPUT_FORMAT.json || !output.stdoutIsTty) return yield* output.printJson(page);
    yield* output.printEntityTable({id: {key: "id"}, domain: [
      {key: "event_type", label: "EVENT"}, {key: "occurred_at", label: "OCCURRED"},
    ], ageKey: null}, page.items);
    if (page.next_cursor) yield* next(page.next_cursor);
  } else {
    const page = yield* fetchPage(RunnerRunsSchema);
    if (output.format === OUTPUT_FORMAT.json || !output.stdoutIsTty) return yield* output.printJson(page);
    yield* output.printEntityTable({id: {key: "id"}, name: {key: "fleet", label: "FLEET"}, domain: [
      {key: "outcome", label: "OUTCOME"}, {key: "kind", label: "KIND"}, {key: "model", label: "MODEL"},
    ], ageKey: null}, page.items.map(row => ({...row, fleet: row.fleet_name ?? row.fleet_id})));
    if (page.next_cursor) yield* next(page.next_cursor);
  }
});

export const runnerUpdate = Effect.fn("runners.update")(function* (kind: RunnerKind, id: string, edit: RunnerEdit) {
  if (edit.policy === undefined && edit.labels === undefined) return yield* Effect.fail(invalidInput("Supply --policy or --labels"));
  const body = yield* runnerEdit(edit);
  const runner = yield* decodePlatform(RunnerMutationSchema, yield* platformRequest({
    path: platformPath(kind.path, id), method: HTTP_METHOD.patch, body,
  }));
  yield* platformResult(runner, "Runner updated", {ID: runner.id, State: runner.status});
});

export const runnerAction = Effect.fn("runners.action")(function* (kind: RunnerKind, id: string, action: RunnerAction) {
  const response = yield* platformRequest({path: platformPath(kind.path, id), method: HTTP_METHOD.patch, body: {action}});
  const runner = yield* decodePlatform(RunnerMutationSchema, response);
  yield* platformResult(runner, "Runner action requested", {ID: runner.id, Action: action, State: runner.status});
});

export const runnerDelete = Effect.fn("runners.delete")(function* (kind: RunnerKind, id: string) {
  yield* platformRequest({path: platformPath(kind.path, id), method: HTTP_METHOD.delete});
  yield* platformResult({id, deleted: true}, "Runner deleted", {ID: id});
});

// A host registers once per owner; the daemon answers a second registration with this code.
const HOST_REGISTERED = "UZ-RUN-033";
/** The way back to a registered host's runner, in the group that owns it. */
const hostRegisteredHint = (kind: RunnerKind): string =>
  `this host is already a runner, and its token was shown once: find its id with \`${group(kind)} list\`, ` +
    `then run \`${group(kind)} rotate-token <RUNNER_ID> --token-out <new-file>\``;

export const runnerRegister = Effect.fn("runners.register")(function* (kind: RunnerKind, host: string, edit: RunnerEdit & {readonly policy: string}, tokenFile: string) {
  const body = {host_id: host, labels: [], ...yield* runnerEdit(edit)};
  // A host registers once per owner, so a retry cannot make a second runner.
  const request = {path: kind.path, method: HTTP_METHOD.post, body};
  return yield* withRunnerTokenFile(tokenFile, (save) => Effect.gen(function* () {
    const answer = yield* platformRequest(request).pipe(Effect.catchIf(
      (error): error is ServerError => error._tag === CLI_ERROR_TAG.server && error.code === HOST_REGISTERED,
      (error) => Effect.fail(new ServerError({
        detail: error.detail, code: error.code, status: error.status, requestId: error.requestId,
        suggestion: hostRegisteredHint(kind),
      })),
    ));
    const registered = yield* decodePlatform(RunnerRegisteredSchema, answer);
    yield* save(registered.runner_token);
    yield* platformResult({runner_id: registered.runner_id, assigned_policy: registered.assigned_policy, token_file: tokenFile}, "Runner registered", {ID: registered.runner_id, "Token file": tokenFile});
  }));
});

export const runnerRotate = Effect.fn("runners.rotate")(function* (kind: RunnerKind, id: string, tokenFile: string) {
  return yield* withRunnerTokenFile(tokenFile, (save) => Effect.gen(function* () {
    const rotated = yield* decodePlatform(RunnerRotatedSchema, yield* platformRequest({
      path: platformPath(kind.path, id), method: HTTP_METHOD.patch, body: {action: RunnerAction.Rotate},
    }));
    yield* save(rotated.runner_token);
    yield* platformResult({id: rotated.id, token_file: tokenFile}, "Runner token rotated", {ID: rotated.id, "Token file": tokenFile});
  }));
});

const runnerEdit = Effect.fn("platform.runners.editInput")(function* (edit: RunnerEdit) {
  const assigned_policy = edit.policy === undefined ? undefined : yield* platformInput(RunnerPolicySchema, yield* readPlatformFile(edit.policy));
  const labels = edit.labels === undefined ? undefined : yield* platformInput(RunnerLabelsSchema,
    [...new Set(edit.labels.split(",").map((label) => label.trim()).filter(Boolean))]);
  return {...assigned_policy === undefined ? {} : {assigned_policy}, ...labels === undefined ? {} : {labels}};
});

function selftestStatus(runner: typeof RunnerDetailSchema.Type): string {
  const completed = runner.selftest_completed_at;
  const requested = runner.selftest_requested_at;
  if (requested !== null && (completed === null || instantNanos(requested) > instantNanos(completed))) return "Pending";
  if (!runner.selftest) return "Not reported";
  if (completed === null || runner.selftest.sandbox_tier !== runner.assigned_policy.sandbox_tier
    || runner.selftest.network_policy !== runner.assigned_policy.network_policy) return "Stale (previous assignment)";
  return runner.selftest.all_ok ? "Passed" : "Failed";
}
