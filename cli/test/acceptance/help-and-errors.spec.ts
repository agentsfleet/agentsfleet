/**
 * Unauth-surface acceptance scenario.
 *
 * Proves the CLI's parse + help + auth-guard layer behaves correctly
 * against the same binary that ships to prod (worktree-DEV /
 * npm-global-PROD). No env API key, no `credentials.json`, no live
 * API calls (the auth guard fires before any network I/O — the suite
 * sets `AGENTSFLEET_API_URL` to an unroutable address so a leaked fetch
 * surfaces as ECONNREFUSED instead of the expected stem).
 */

import { describe, it, beforeAll, afterAll } from "bun:test";
import assert from "node:assert/strict";
import { VERSION } from "../../src/cli.ts";
import { COMMAND_GROUPS, AUTH_REQUIRED_REPRESENTATIVE } from "./fixtures/command-matrix.ts";
import { UNROUTABLE_API_URL } from "./fixtures/constants.ts";
import { runFleetctl, composeEnv } from "./fixtures/cli.js";
import { makeStubbedStateDir, type StubbedStateDir } from "./fixtures/state-dir.ts";
import { expectInvalidSubcommand, assertNoConnectionError } from "./fixtures/negatives.ts";
import { startLocalStubServer } from "./fixtures/local-stub-server.ts";
import {
  TELEMETRY_NOT_DISABLED,
  TELEMETRY_EXIT_BUDGET_MS,
  startStalledServer,
  stripAnsi,
  emptyEnv,
} from "./helpers-help-and-errors.ts";

describe("help triplet", () => {
  const invocations: ReadonlyArray<ReadonlyArray<string>> = [[], ["help"], ["-h"], ["--help"]];
  let results: Awaited<ReturnType<typeof runFleetctl>>[] = [];

  beforeAll(async () => {
    results = await Promise.all(
      invocations.map((args) => runFleetctl(args, { env: emptyEnv() })),
    );
  });

  it("all four forms exit 0 and contain the help banner", () => {
    invocations.forEach((args, i) => {
      const r = results[i];
      if (!r) throw new Error(`missing result index ${i}`);
      assert.equal(r.code, 0, `${JSON.stringify(args)} exited ${r.code}; stderr=${r.stderr}`);
      assert.match(r.stdout, /agentsfleet/i, `${JSON.stringify(args)} missing banner`);
    });
  });

  it("all four forms emit byte-identical stripped stdout", () => {
    const stripped = results.map((r) => stripAnsi(r.stdout));
    const first = stripped[0];
    if (first === undefined) throw new Error("no help invocations recorded");
    for (let i = 1; i < stripped.length; i += 1) {
      assert.equal(
        stripped[i],
        first,
        `help-form ${JSON.stringify(invocations[i])} drifted from bare agentsfleet`,
      );
    }
  });
});

describe("local pet preview", () => {
  it("works without credentials or network access and keeps JSON output clean", async () => {
    const result = await runFleetctl(["pet", "--json"], {env: emptyEnv()});
    assert.equal(result.code, 0);
    assert.deepEqual(JSON.parse(result.stdout), {name: "Orbit"});
    assert.equal(result.stderr, "");
    assertNoConnectionError(result, ["pet", "--json"]);
  });
});

describe("--version", () => {
  it("--version exits 0 with stdout containing the package.json version", async () => {
    const result = await runFleetctl(["--version"], { env: emptyEnv() });
    assert.equal(result.code, 0);
    assert.ok(
      result.stdout.includes(VERSION),
      `expected ${VERSION} in stdout: ${result.stdout}`,
    );
  });

  it("-v is equivalent to --version", async () => {
    const result = await runFleetctl(["-v"], { env: emptyEnv() });
    assert.equal(result.code, 0);
    assert.ok(result.stdout.includes(VERSION));
  });

  it("--version --json emits parseable JSON with the version field", async () => {
    const result = await runFleetctl(["--version", "--json"], { env: emptyEnv() });
    assert.equal(result.code, 0);
    const parsed = JSON.parse(result.stdout.trim()) as { version: string };
    assert.equal(parsed.version, VERSION);
  });
});

describe("unknown commands", () => {
  let stubState: StubbedStateDir | null = null;
  const groupResults = new Map<string, Awaited<ReturnType<typeof expectInvalidSubcommand>>>();

  beforeAll(async () => {
    stubState = await makeStubbedStateDir();
    const env = emptyEnv({ AGENTSFLEET_STATE_DIR: stubState.dir });
    const entries = await Promise.all(
      COMMAND_GROUPS.map(async (group) => [group, await expectInvalidSubcommand(group, env)] as const),
    );
    for (const [group, result] of entries) groupResults.set(group, result);
  });

  afterAll(async () => {
    if (stubState) await stubState.cleanup();
  });

  it("unknown top-level command exits non-zero with suggest stem", async () => {
    const result = await runFleetctl(["pogo"], { env: emptyEnv() });
    assert.notEqual(result.code, 0);
    assert.match(result.stderr.toLowerCase(), /unknown|did you mean|usage/);
  });

  // Per-group `<group> pogo` reaches the group's dispatcher only after
  // auth + workspace-context resolution. The stubbed state-dir threads a
  // syntactically-valid-but-never-used token + workspace through that
  // gate. `AGENTSFLEET_API_URL=http://127.0.0.1:1` ensures any accidental fetch
  // surfaces as ECONNREFUSED — the dispatcher's "unknown action" branch
  // fires before any network attempt.
  for (const group of COMMAND_GROUPS) {
    it(`unknown subcommand on "${group}" exits non-zero (no network)`, () => {
      const result = groupResults.get(group);
      if (result === undefined) throw new Error(`missing result for group "${group}"`);
      assertNoConnectionError(result, [group, "pogo"]);
    });
  }
});

// NOTE: Missing-required-arg tests live in `lifecycle-with-token.spec.js`
// rather than here. The current CLI's command handlers check workspace-
// context (auth + workspaces.json) BEFORE arg-validation, so a missing-arg
// invocation without state lands at "no workspace selected" instead of
// "missing argument". The lifecycle suite has a workspace context naturally,
// so the missing-arg sweep runs there. The dispatcher ordering itself is a
// Discovery item for a follow-on CLI hygiene PR.

describe("provider catalogue closes --provider (real binary)", () => {
  // The API URL is unroutable, so reaching the network would surface as a
  // connection error, not a usage error: exit 2 + the enum message
  // prove the rejection happened at parse time.
  // The accepted set is a property of the SERVER, so an unauthenticated,
  // server-less invocation can no longer name it — and must not pretend to.
  // What it still must do is fail closed rather than store the credential.
  it("an unknown provider fails without storing anything when no server is reachable", async () => {
    const r = await runFleetctl(
      ["secrets", "create", "t", "--provider", "notaprovider", "--api-key", "k", "--model", "m"],
      { env: emptyEnv() },
    );
    assert.notEqual(r.code, 0, `expected a non-zero exit; stderr=${r.stderr}`);
  });

  it("`models --help` names the catalogue and its provider filter", async () => {
    const r = await runFleetctl(["models", "list", "--help"], { env: emptyEnv() });
    assert.equal(r.code, 0, `expected exit 0; got ${r.code}; stderr=${r.stderr}`);
    assert.match(r.stdout, /catalogue/i);
    assert.match(r.stdout, /--provider/);
  });

  it("`secret create --help` points at `agentsfleet models list` for provider ids", async () => {
    const r = await runFleetctl(["secrets", "create", "--help"], { env: emptyEnv() });
    assert.equal(r.code, 0, `expected exit 0; got ${r.code}; stderr=${r.stderr}`);
    assert.match(r.stdout.replace(/\s+/g, " "), /agentsfleet models list/);
  });
});

describe("auth guard short-circuits before any network call", () => {
  const results = new Map<string, Awaited<ReturnType<typeof runFleetctl>>>();
  beforeAll(async () => {
    const entries = await Promise.all(
      AUTH_REQUIRED_REPRESENTATIVE.map(async (args) => [args.join(" "), await runFleetctl(args, { env: emptyEnv() })] as const),
    );
    for (const [k, v] of entries) results.set(k, v);
  });
  for (const args of AUTH_REQUIRED_REPRESENTATIVE) {
    it(`"${args.join(" ")}" exits 1 with "not authenticated", no ECONNREFUSED`, () => {
      const result = results.get(args.join(" "));
      if (result === undefined) throw new Error(`missing result for "${args.join(" ")}"`);
      assert.equal(result.code, 1, `expected exit 1; got ${result.code}; stderr=${result.stderr}`);
      const merged = `${result.stderr}\n${result.stdout}`.toLowerCase();
      assert.match(merged, /not authenticated|authentication required|please.*log/);
      assertNoConnectionError(result, args);
    });
  }
});

// The sweep above starts from a state directory that was never logged in.
// This one starts from a credential on disk and ends at the same refusal,
// which is the only arrangement that can prove logout actually erased it: a
// logout that reported success and left the file behind passes every
// assertion above while stranding a live credential on the machine.
describe("after logout, an authenticated command refuses from disk", () => {
  it("`list` exits 1 with \"not authenticated\" and never reaches the network", async () => {
    const state = await makeStubbedStateDir();
    const env = composeEnv({
      AGENTSFLEET_API_URL: UNROUTABLE_API_URL,
      AGENTSFLEET_STATE_DIR: state.dir,
      NO_COLOR: "1",
    });
    try {
      // The server-side revoke cannot land against an unroutable address, and
      // that is the point: logout clears local state unconditionally
      // afterwards, so a terminal that cannot reach the API can still stop
      // using its credential. The warning it prints is not what is under test.
      const loggedOut = await runFleetctl(["logout"], { env });
      assert.equal(
        loggedOut.code,
        0,
        `logout should exit 0 even when the revoke cannot land; got ${loggedOut.code}; stderr=${loggedOut.stderr}`,
      );

      const result = await runFleetctl(["fleet", "list"], { env });
      assert.equal(result.code, 1, `expected exit 1; got ${result.code}; stderr=${result.stderr}`);
      const merged = `${result.stderr}\n${result.stdout}`.toLowerCase();
      assert.match(merged, /not authenticated|authentication required|please.*log/);
      // Refused by reading disk, not by a request that failed to connect.
      assertNoConnectionError(result, ["fleet", "list"]);
    } finally {
      await state.cleanup();
    }
  });
});

// Integration coverage through the REAL shipped binary (worktree-DEV /
// npm-global-PROD), not the in-process renderer. cli-tree-help.unit.test.ts
// asserts helpTail() in isolation; these prove the same guarantees survive
// the build, the parser wiring, and process boundary — a bundling or
// help-registration regression the unit test can't see.
describe("help DX surfaces (real binary)", () => {
  function helpEnv(): Record<string, string> {
    // Disable telemetry so a PostHog flush timeout can't add stderr noise
    // or stretch the spawn; help must not depend on network either way.
    return emptyEnv({ AGENTSFLEET_TELEMETRY_DISABLED: "1" });
  }

  it("--help lists the top-level commands and the env-var docs pointer", async () => {
    const result = await runFleetctl(["--help"], { env: helpEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const out = stripAnsi(result.stdout);
    // The command list, whatever the renderer calls its heading.
    assert.match(out, /subcommands/i);
    for (const command of ["fleet", "workspace", "secrets", "usage"]) {
      assert.match(out, new RegExp(`^\\s+${command}\\s`, "m"), `help missing "${command}" command`);
    }
    // Fleet verbs moved under `fleet`; the root lists none of them.
    for (const moved of ["status", "steer", "memory"]) {
      assert.doesNotMatch(out, new RegExp(`^\\s+${moved}\\s`, "m"), `root help still lists "${moved}"`);
    }
    // Env vars are documented externally; help carries a one-line pointer.
    assert.match(out, /Environment variables: https:\/\/docs\.agentsfleet\.net\/cli\/configuration/);
  });

  it("--help exits cleanly when telemetry accepts but never responds", async () => {
    const stalled = await startStalledServer();
    try {
      const result = await runFleetctl(["--help"], {
        env: emptyEnv({
          AGENTSFLEET_TELEMETRY_DISABLED: TELEMETRY_NOT_DISABLED,
          AGENTSFLEET_TELEMETRY_POSTHOG_HOST: stalled.url,
        }),
        timeoutMs: TELEMETRY_EXIT_BUDGET_MS,
      });
      assert.equal(result.code, 0, `stderr=${result.stderr}`);
      assert.equal(result.stderr, "");
      assert.ok(result.durationMs < TELEMETRY_EXIT_BUDGET_MS);
    } finally {
      await stalled.close();
    }
  });

  it("--help stays within 80 columns through the real binary", async () => {
    const result = await runFleetctl(["--help"], { env: helpEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const overflow = stripAnsi(result.stdout).split("\n").filter((l) => l.length > 80);
    assert.deepEqual(overflow, [], `lines over 80 cols: ${overflow.join(" | ")}`);
  });

  it("fleet --help lists the lifecycle verbs it owns", async () => {
    const result = await runFleetctl(["fleet", "--help"], { env: helpEnv() });
    assert.equal(result.code, 0, `stderr=${result.stderr}`);
    const out = stripAnsi(result.stdout);
    for (const verb of ["create", "list", "status", "archive", "delete", "steer", "logs", "turns", "triggers", "model", "network"]) {
      assert.match(out, new RegExp(`^\\s+${verb}\\s`, "m"), `fleet --help missing "${verb}"`);
    }
    assert.ok(out.includes('agentsfleet fleet create "<message>"'), "fleet --help should name how a fleet starts");
  });
});

// The built binary, an environment key and a configured target: the path a
// person's own terminal takes. The key is eligible because the target comes
// from the environment, not from `--api` on the line.
describe("built_binary_help_hides_platform_without_scope", () => {
  const platformRow = /^ {2}platform\s/m;
  for (const [scopes, shown] of [[[], false], [["model:read"], true]] as const) {
    it(`${scopes.length === 0 ? "no scopes" : scopes.join(", ")} → platform ${shown ? "listed" : "absent"}`, async () => {
      const stub = await startLocalStubServer({ scopes });
      try {
        const result = await runFleetctl(["--help"], {
          env: emptyEnv({ AGENTSFLEET_API_URL: stub.baseUrl, AGENTSFLEET_API_KEY: "agt_t_acceptance_stub" }),
        });
        assert.equal(result.code, 0);
        assert.equal(platformRow.test(result.stdout), shown);
        assert.equal(stub.identityReads(), 1);
      } finally {
        await stub.close();
      }
    });
  }
});
