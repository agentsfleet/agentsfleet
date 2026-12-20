// withCommandInstrumentation coverage. Adapted from Supabase's
// command-instrumentation.unit.test.ts — agentsfleet reads argv from
// process.argv.slice(2) instead of a Stdio service, so the tests stub
// process.argv in beforeEach. CommandRuntime is provided via the
// dedicated fixture layer (commandRuntimeFromValuesLayer).

import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { Effect, Exit, Layer, Option } from "effect";
import {
  commandRuntimeFromValuesLayer,
} from "../../src/runtime/command-runtime.service.ts";
import {
  CurrentAnalyticsContext,
  withAnalyticsContext,
} from "../../src/services/telemetry/analytics-context.ts";
import { Analytics } from "../../src/services/telemetry/analytics.service.ts";
import { withCommandInstrumentation } from "../../src/services/telemetry/command-instrumentation.ts";

interface CapturedEvent {
  event: string;
  properties: Record<string, unknown>;
}

function mockContextualAnalytics() {
  const captured: CapturedEvent[] = [];
  const layer = Layer.succeed(
    Analytics,
    Analytics.of({
      capture: (event: string, properties: Record<string, unknown> = {}) =>
        Effect.gen(function* () {
          const context = yield* CurrentAnalyticsContext;
          captured.push({
            event,
            properties: { ...context, ...properties },
          });
        }),
      identify: () => Effect.void,
      alias: () => Effect.void,
      groupIdentify: () => Effect.void,
    }),
  );
  return { layer, captured };
}

function commandLayer(commandPath: ReadonlyArray<string>, commandRunId = "rid-fixture-1") {
  return commandRuntimeFromValuesLayer({
    commandPath,
    commandRunId,
  });
}

let savedArgv: string[];

beforeEach(() => {
  savedArgv = process.argv;
});

afterEach(() => {
  process.argv = savedArgv;
});

function setArgv(args: ReadonlyArray<string>): void {
  process.argv = ["node", "agentsfleet", ...args];
}

const runInstrumented = async (opts: {
  argv: ReadonlyArray<string>;
  commandPath: ReadonlyArray<string>;
  commandRunId?: string | undefined;
  instrumentation?: Parameters<typeof withCommandInstrumentation>[0] | undefined;
  body?: Effect.Effect<void, unknown, Analytics> | undefined;
}) => {
  setArgv(opts.argv);
  const analytics = mockContextualAnalytics();
  const body = opts.body ?? Effect.void;
  const wrap =
    opts.instrumentation === undefined
      ? withCommandInstrumentation()
      : withCommandInstrumentation(opts.instrumentation);
  await Effect.runPromise(
    body.pipe(
      wrap,
      Effect.provide(analytics.layer),
      Effect.provide(commandLayer(opts.commandPath, opts.commandRunId)),
    ),
  );
  return analytics.captured;
};

describe("withCommandInstrumentation", () => {
  it("creates a command span and annotates it with command metadata (analytics off)", async () => {
    const captured = await runInstrumented({
      argv: ["workspace", "list"],
      commandPath: ["workspace", "list"],
      instrumentation: { analytics: false },
      body: Effect.gen(function* () {
        const span = yield* Effect.currentSpan;
        expect(span.name).toBe("cli.workspace.list");
        expect(span.attributes.get("command")).toBe("workspace list");
        expect(typeof span.attributes.get("command_run_id")).toBe("string");
      }),
    });
    expect(captured).toEqual([]);
  });

  it("emits cli_command_executed with command / flags_used / flag_values / exit_code / duration_ms", async () => {
    const captured = await runInstrumented({
      argv: ["start", "--detach", "--exclude=auth"],
      commandPath: ["start"],
    });
    expect(captured).toHaveLength(1);
    const evt = captured[0]!;
    expect(evt.event).toBe("cli_command_executed");
    expect(evt.properties.command).toBe("start");
    expect(evt.properties.flags_used).toEqual(["detach", "exclude"]);
    expect(evt.properties.flag_values).toEqual({});
    expect(evt.properties.exit_code).toBe(0);
    expect(typeof evt.properties.duration_ms).toBe("number");
    expect(typeof evt.properties.command_run_id).toBe("string");
  });

  it("shares command_run_id across user captures and the cli_command_executed event", async () => {
    const captured = await runInstrumented({
      argv: ["start"],
      commandPath: ["start"],
      body: Effect.gen(function* () {
        const svc = yield* Analytics;
        const ctx = yield* CurrentAnalyticsContext;
        yield* svc.capture("cli_stack_started", { command_run_id: ctx.command_run_id });
      }),
    });
    expect(captured).toHaveLength(2);
    const [milestone, command] = captured;
    expect(milestone?.event).toBe("cli_stack_started");
    expect(command?.event).toBe("cli_command_executed");
    expect(typeof milestone?.properties.command_run_id).toBe("string");
    expect(milestone?.properties.command_run_id).toBe(command?.properties.command_run_id);
  });

  it("captures failed commands with exit_code=1 and re-raises the cause", async () => {
    setArgv(["login"]);
    const analytics = mockContextualAnalytics();
    const program = withCommandInstrumentation()(Effect.fail(new Error("boom"))).pipe(
      Effect.provide(analytics.layer),
      Effect.provide(commandLayer(["login"])),
      Effect.exit,
    );
    const exit = await Effect.runPromise(program);
    expect(Exit.isFailure(exit)).toBe(true);
    expect(analytics.captured).toHaveLength(1);
    expect(analytics.captured[0]?.event).toBe("cli_command_executed");
    expect(analytics.captured[0]?.properties.exit_code).toBe(1);
  });

  it("captures flag values only for keys in the allowedFlagValues allowlist", async () => {
    const captured = await runInstrumented({
      argv: ["start", "--detach", "--mode=docker", "--exclude", "auth", "--exclude", "storage"],
      commandPath: ["start"],
      instrumentation: {
        flags: {
          stack: "default",
          mode: "docker" as const,
          exclude: ["auth", "storage"],
          serviceVersion: [] as string[],
          detach: true,
        },
        allowedFlagValues: ["exclude", "mode", "stack"],
      },
    });
    expect(captured).toHaveLength(1);
    const evt = captured[0]!;
    expect(evt.properties.flags_used).toEqual(["detach", "exclude", "mode"]);
    expect(evt.properties.flag_values).toEqual({
      exclude: ["auth", "storage"],
      mode: "docker",
    });
  });

  it("emits kebab-case keys for camelCase allowlist entries only when the flag is used", async () => {
    const captured = await runInstrumented({
      argv: ["login", "--name", "my-machine", "--no-browser"],
      commandPath: ["login"],
      instrumentation: {
        flags: {
          token: Option.none<string>(),
          name: "my-machine",
          noBrowser: true,
        },
        allowedFlagValues: ["token", "name", "noBrowser"],
      },
    });
    expect(captured).toHaveLength(1);
    const evt = captured[0]!;
    expect(evt.properties.flags_used).toEqual(["name", "no-browser"]);
    expect(evt.properties.flag_values).toMatchObject({
      name: "my-machine",
      "no-browser": true,
    });
  });

  it.each([
    {
      label: "ignores undefined flag values in flag_values output",
      argv: ["start", "--mode=docker"],
      commandPath: ["start"],
      instrumentation: {
        flags: { mode: "docker", absent: undefined as unknown as string },
        allowedFlagValues: ["mode", "absent"],
      } as Parameters<typeof withCommandInstrumentation>[0],
      expectedUsed: ["mode"],
      expectedValues: { mode: "docker" },
    },
    {
      label: "unwraps Option.none flag values to omitted analytics fields",
      argv: ["login", "--token"],
      commandPath: ["login"],
      instrumentation: {
        flags: { token: Option.none<string>() },
        allowedFlagValues: ["token"],
      } as Parameters<typeof withCommandInstrumentation>[0],
      expectedUsed: ["token"],
      expectedValues: {},
    },
    {
      label: "unwraps Option.some flag values into analytics fields",
      argv: ["login", "--token"],
      commandPath: ["login"],
      instrumentation: {
        flags: { token: Option.some("token-fixture") },
        allowedFlagValues: ["token"],
      } as Parameters<typeof withCommandInstrumentation>[0],
      expectedUsed: ["token"],
      expectedValues: { token: "token-fixture" },
    },
    {
      label: "collapses duplicate --flag occurrences in flags_used to a single sorted entry",
      argv: ["start", "--exclude=a", "--exclude", "b", "--exclude=c"],
      commandPath: ["start"],
      instrumentation: undefined,
      expectedUsed: ["exclude"],
      expectedValues: {},
    },
    {
      label: "ignores positional arguments (only --flags count as flags_used)",
      argv: ["workspace", "create", "my-ws"],
      commandPath: ["workspace", "create"],
      instrumentation: undefined,
      expectedUsed: [],
      expectedValues: {},
    },
  ])("$label", async ({ argv, commandPath, instrumentation, expectedUsed, expectedValues }) => {
    const captured = await runInstrumented({ argv, commandPath, instrumentation });
    expect(captured[0]?.properties.flags_used).toEqual(expectedUsed);
    expect(captured[0]?.properties.flag_values).toEqual(expectedValues);
  });

  it("propagates outer withAnalyticsContext groups into the wrapped command body", async () => {
    setArgv(["start"]);
    const analytics = mockContextualAnalytics();
    const program = Effect.gen(function* () {
      const ctx = yield* CurrentAnalyticsContext;
      expect(ctx.groups).toEqual({ workspace: "ws-1" });
    }).pipe(
      withAnalyticsContext({ groups: { workspace: "ws-1" } }),
      withCommandInstrumentation({ analytics: false }),
      Effect.provide(analytics.layer),
      Effect.provide(commandLayer(["start"])),
    );
    await Effect.runPromise(program);
  });

  it("emits the configured CommandRuntime.commandRunId on the analytics event", async () => {
    const captured = await runInstrumented({
      argv: ["start"],
      commandPath: ["start"],
      commandRunId: "rid-custom-42",
    });
    expect(captured[0]?.properties.command_run_id).toBe("rid-custom-42");
  });
});
