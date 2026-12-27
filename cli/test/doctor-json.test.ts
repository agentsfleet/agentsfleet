import { test } from "bun:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { runCli } from "../src/cli.ts";
import { asFetchOverride, makeHeaders, type ResponseLike } from "./helpers.ts";
import { bufferStream, withFreshStateDir } from "./helpers-cli-state.ts";

interface DoctorCheck {
  name: string;
  ok: boolean;
  detail?: string;
}

interface DoctorResult {
  ok: boolean;
  api_url: string;
  checks: DoctorCheck[];
}


async function withStateDir<T>(
  opts: { workspace?: string },
  fn: () => Promise<T>,
): Promise<T> {
  return withFreshStateDir(async (dir) => {
    if (opts.workspace) {
      await fs.writeFile(
        path.join(dir, "workspaces.json"),
        `${JSON.stringify({ current_workspace_id: opts.workspace, items: [{ workspace_id: opts.workspace }] }, null, 2)}\n`,
        "utf8",
      );
    }
    return await fn();
  });
}

function jsonResponse(body: unknown, status = 200): ResponseLike {
  return {
    ok: status >= 200 && status < 300,
    status,
    statusText: status === 200 ? "OK" : "ERR",
    headers: makeHeaders([]),
    text: async () => JSON.stringify(body),
  };
}

test("doctor --json: all checks pass → ok=true, exit 0, 3 named checks", async () => {
  await withStateDir({ workspace: "ws_test" }, async () => {
    const out = bufferStream();
    const err = bufferStream();
    const fetchImpl = asFetchOverride(async (url) => {
      if (url.endsWith("/healthz"))
        return jsonResponse({ status: "ok", service: "agentsfleetd" });
      if (url.includes("/v1/workspaces/ws_test/fleets"))
        return jsonResponse({ items: [] });
      return jsonResponse({ error_code: "NOT_FOUND" }, 404);
    });
    const code = await runCli(["--json", "doctor"], {
      env: { ...process.env, AGENTSFLEET_API_KEY: "agt_t_test" },
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 0);
    const parsed = JSON.parse(out.read()) as DoctorResult;
    assert.equal(parsed.ok, true);
    assert.equal(typeof parsed.api_url, "string");
    const names = parsed.checks.map((c) => c.name);
    assert.deepEqual(names, [
      "server_reachable",
      "workspace_selected",
      "workspace_binding_valid",
    ]);
    assert.equal(
      parsed.checks.every((c) => c.ok === true),
      true,
    );
  });
});

test("doctor --json: server unreachable → server_reachable false, exit 1", async () => {
  await withStateDir({ workspace: "ws_test" }, async () => {
    const out = bufferStream();
    const err = bufferStream();
    const fetchImpl = asFetchOverride(async () => {
      throw new Error("connect ECONNREFUSED");
    });
    const code = await runCli(["--json", "doctor"], {
      env: { ...process.env, AGENTSFLEET_API_KEY: "agt_t_test" },
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 1);
    const parsed = JSON.parse(out.read()) as DoctorResult;
    assert.equal(parsed.ok, false);
    const reachable = parsed.checks.find((c) => c.name === "server_reachable");
    assert.equal(reachable?.ok, false);
    assert.match(reachable?.detail ?? "", /ECONNREFUSED/);
  });
});

test("doctor --json: no workspace selected → workspace_selected false, binding skipped", async () => {
  await withStateDir({}, async () => {
    const out = bufferStream();
    const err = bufferStream();
    const fetchImpl = asFetchOverride(async (url) => {
      if (url.endsWith("/healthz")) return jsonResponse({ status: "ok" });
      throw new Error("unexpected request: " + url);
    });
    const code = await runCli(["--json", "doctor"], {
      env: { ...process.env, AGENTSFLEET_API_KEY: "agt_t_test" },
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 1);
    const parsed = JSON.parse(out.read()) as DoctorResult;
    const selected = parsed.checks.find((c) => c.name === "workspace_selected");
    const binding = parsed.checks.find(
      (c) => c.name === "workspace_binding_valid",
    );
    assert.equal(selected?.ok, false);
    assert.match(selected?.detail ?? "", /workspace create <name>/);
    assert.equal(binding?.ok, false);
    assert.match(binding?.detail ?? "", /skipped/);
  });
});

test("doctor --json: token bound to wrong workspace → binding false, exit 1", async () => {
  await withStateDir({ workspace: "ws_test" }, async () => {
    const out = bufferStream();
    const err = bufferStream();
    const fetchImpl = asFetchOverride(async (url) => {
      if (url.endsWith("/healthz")) return jsonResponse({ status: "ok" });
      if (url.includes("/v1/workspaces/ws_test/fleets")) {
        return jsonResponse(
          { error_code: "UZ-AUTH-001", detail: "Workspace access denied" },
          403,
        );
      }
      throw new Error("unexpected request: " + url);
    });
    const code = await runCli(["--json", "doctor"], {
      env: { ...process.env, AGENTSFLEET_API_KEY: "agt_t_test" },
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 1);
    const parsed = JSON.parse(out.read()) as DoctorResult;
    const binding = parsed.checks.find(
      (c) => c.name === "workspace_binding_valid",
    );
    assert.equal(binding?.ok, false);
    assert.match(binding?.detail ?? "", /UZ-AUTH-001/);
    assert.match(binding?.detail ?? "", /workspace this credential can access/);
  });
});

test("doctor without local auth → AUTH_REQUIRED before any HTTP", async () => {
  await withStateDir({ workspace: "ws_test" }, async () => {
    const out = bufferStream();
    const err = bufferStream();
    let fetchCalls = 0;
    const fetchImpl = asFetchOverride(async () => {
      fetchCalls += 1;
      throw new Error("should not be called");
    });
    const env = { ...process.env };
    delete env.API_KEY;
    delete env.AGENTSFLEET_API_KEY;
    const code = await runCli(["--json", "doctor"], {
      env,
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 1);
    assert.equal(fetchCalls, 0);
    const parsed = JSON.parse(err.read()) as { error: { code: string } };
    assert.equal(parsed.error.code, "AUTH_REQUIRED");
  });
});

test("doctor --json: runs healthz and ?limit=1 binding probe concurrently while preserving check order", async () => {
  await withStateDir({ workspace: "ws_test" }, async () => {
    const out = bufferStream();
    const err = bufferStream();
    const urls: string[] = [];
    const bothStarted = Promise.withResolvers<void>();
    const bindingFinished = Promise.withResolvers<void>();
    let healthzArrived = false;
    let bindingArrived = false;

    const fetchImpl = asFetchOverride(async (url) => {
      urls.push(url);
      if (url.endsWith("/healthz")) {
        healthzArrived = true;
        if (bindingArrived) bothStarted.resolve();
        // Wait for the binding probe to arrive AND finish first; a serial
        // implementation would deadlock here instead of completing immediately.
        await bothStarted.promise;
        await bindingFinished.promise;
        return jsonResponse({ status: "ok", service: "agentsfleetd" });
      }
      if (url.includes("/v1/workspaces/ws_test/fleets")) {
        bindingArrived = true;
        if (healthzArrived) bothStarted.resolve();
        await bothStarted.promise;
        const res = jsonResponse({ items: [] });
        bindingFinished.resolve();
        return res;
      }
      throw new Error("unexpected request: " + url);
    });

    const code = await runCli(["--json", "doctor"], {
      env: { ...process.env, AGENTSFLEET_API_KEY: "agt_t_test" },
      stdout: out.stream,
      stderr: err.stream,
      fetchImpl,
    });
    assert.equal(code, 0);
    const fleetsUrl = urls.find((u) => u.includes("/v1/workspaces/ws_test/fleets"));
    assert.ok(fleetsUrl, "expected binding probe request");
    assert.equal(new URL(fleetsUrl).searchParams.get("limit"), "1");
    const parsed = JSON.parse(out.read()) as DoctorResult;
    assert.equal(parsed.ok, true);
    assert.deepEqual(
      parsed.checks.map((c) => c.name),
      ["server_reachable", "workspace_selected", "workspace_binding_valid"],
    );
  });
});
