// Fixture secret bags, the platform workspace record, the task goal check, the platform model and web vendor keys.

import { beforeEach, describe, expect, spyOn, test } from "bun:test";
import { readFile, writeFile } from "node:fs/promises";
import { z } from "zod";
import { configureWebVendors } from "./bootstrap-vault";
import { configureConnector, configureDecisions, configureModel, configureScheduler, configureSigning, persistWorkspace } from "./bootstrap";
import { APP_NAMES, DECISION_ID, fakeFetch, fakeRequest, FIXTURE_WORKSPACE, GITHUB_FIELDS, GITHUB_NAMES, installHooks, LINEAR_FIELDS, LINEAR_NAMES, MODELS_PATH, PLATFORM_KEYS_PATH, root, SECRET_BAG, SECRETS_PATH, SLACK_FIELDS, SLACK_NAMES } from "./bootstrap.fixture";

installHooks();

describe("fixture secret bags", () => {
  test("local signing is created once and kept after lost acknowledgement", async () => {
    let bag: z.infer<typeof SECRET_BAG> | undefined;
    let writes = 0;
    let loseAcknowledgement = true;
    const request = fakeRequest((method, url, body) => {
      expect(url).toBe(SECRETS_PATH);
      if (method === "GET") return { secrets: bag ? [{ name: bag.name }] : [] };
      expect(method).toBe("POST");
      // Plain matchers: Bun's toMatchObject writes asymmetric matchers into the received object.
      const posted = SECRET_BAG.parse(structuredClone(body));
      expect(posted.name).toBe("approval-signing");
      expect(posted.data.webhook_secret).toMatch(/^[a-f0-9]{64}$/);
      bag = posted;
      writes++;
      if (loseAcknowledgement) {
        loseAcknowledgement = false;
        throw new Error("reply lost");
      }
      return {};
    });
    await configureSigning(fakeRequest(() => expect.unreachable("must not access another platform workspace")), FIXTURE_WORKSPACE, "other");
    await expect(configureSigning(request, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE)).rejects.toThrow(/reply lost/);
    const original = structuredClone(bag);
    await configureSigning(request, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE);
    await configureSigning(request, FIXTURE_WORKSPACE);
    expect(writes).toBe(1);
    expect(bag).toEqual(original);
    bag = undefined;
    await configureSigning(request, FIXTURE_WORKSPACE);
    expect(writes).toBe(2);
  });

  test("local scheduler bag is read from the emulator and kept once", async () => {
    const token = Buffer.from('{"UserID":"defaultUser","Password":"defaultPassword"}').toString("base64");
    let bag: z.infer<typeof SECRET_BAG> | undefined;
    let writes = 0;
    let keyReads = 0;
    const emulator = spyOn(globalThis, "fetch").mockImplementation(fakeFetch(async (url, init) => {
      expect(url).toBe("http://127.0.0.1:18080/v2/keys");
      expect(new Headers(init?.headers).get("Authorization")).toBe(`Bearer ${token}`);
      keyReads++;
      return Response.json({ current: "sig_current", next: "sig_next" });
    }));
    const request = fakeRequest((method, url, body) => {
      expect(url).toBe(SECRETS_PATH);
      if (method === "GET") return { secrets: bag ? [{ name: bag.name }] : [] };
      expect(method).toBe("POST");
      bag = SECRET_BAG.parse(structuredClone(body));
      writes++;
      return {};
    });
    await configureScheduler(fakeRequest(() => expect.unreachable("must not access another platform workspace")), FIXTURE_WORKSPACE, "18080", "other");
    expect(keyReads).toBe(0);
    await configureScheduler(request, FIXTURE_WORKSPACE, "18080", FIXTURE_WORKSPACE);
    expect(bag).toEqual({ name: "qstash", data: { token, url: "http://127.0.0.1:18080/v2",
      current_signing_key: "sig_current", next_signing_key: "sig_next" } });
    await configureScheduler(request, FIXTURE_WORKSPACE, "18080");
    expect(writes).toBe(1);
    const noWrite = fakeRequest(() => expect.unreachable("a failed read must not reach the secrets API"));
    const silent = /QStash emulator did not answer/;
    emulator.mockImplementation(fakeFetch(async () => new Response("down", { status: 503 })));
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "18080")).rejects.toThrow(silent);
    emulator.mockImplementation(fakeFetch(async () => { throw new TypeError("connection refused"); }));
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "18080")).rejects.toThrow(silent);
    emulator.mockImplementation(fakeFetch(async () => Response.json({ current: "sig_current", next: "" })));
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "18080")).rejects.toMatchObject({ name: "ZodError" });
    emulator.mockImplementation(fakeFetch(async () => Response.json({ current: "sig_current" })));
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "18080")).rejects.toMatchObject({ name: "ZodError" });
    emulator.mockImplementation(fakeFetch(async () => expect.unreachable("a malformed port must not reach the emulator")));
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "18o80")).rejects.toMatchObject({ name: "ZodError" });
    await expect(configureScheduler(noWrite, FIXTURE_WORKSPACE, "")).rejects.toMatchObject({ name: "ZodError" });
  });

  test("connector apps come from the caller or one op read per field", async () => {
    let saved: unknown[] = [];
    let calls: string[][] = [];
    const request = fakeRequest((method, url, body) => {
      expect(url).toBe(SECRETS_PATH);
      if (method === "GET") return { secrets: [] };
      saved.push(body);
      return {};
    });
    const op = async (args: string[]): Promise<string> => {
      calls.push(args);
      if (args[0] === "item") return JSON.stringify([
        { title: "github-app", vault: { id: "vault-dev", name: "ZMB_CD_DEV" } },
        { title: "github-app", vault: { id: "vault-prod", name: "ZMB_CD_PROD" } },
      ]);
      return `from-op:${args[2]}`;
    };
    const run = async (): Promise<void> => {
      calls = [];
      saved = [];
      await configureConnector(request, FIXTURE_WORKSPACE, op);
    };
    const fromOp = (vault: string, bag: string, fields: string[]) =>
      ({ name: bag, data: Object.fromEntries(fields.map((field) => [field, `from-op:op://${vault}/${bag}/${field}`])) });

    // A burst machine passes every field of every app in: no 1Password at all.
    for (const name of APP_NAMES) process.env[name] = `given-${name}`;
    await run();
    expect(calls).toEqual([]);
    expect(saved).toEqual([
      { name: "github-app", data: Object.fromEntries(GITHUB_FIELDS.map((field, index) => [field, `given-${GITHUB_NAMES[index]}`])) },
      { name: "linear-app", data: Object.fromEntries(LINEAR_FIELDS.map((field, index) => [field, `given-${LINEAR_NAMES[index]}`])) },
      { name: "slack-app", data: Object.fromEntries(SLACK_FIELDS.map((field, index) => [field, `given-${SLACK_NAMES[index]}`])) },
    ]);

    // One GitHub field missing: all six come from 1Password, never a mix; Linear and Slack stay the caller's.
    delete process.env.LOCAL_GITHUB_WEBHOOK_SECRET;
    delete process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT;
    await run();
    expect(calls[0]).toEqual(["item", "list", "--format", "json"]);
    expect(calls.slice(1)).toEqual(GITHUB_FIELDS.map((field) => ["read", "--no-newline", `op://vault-dev/github-app/${field}`]));
    expect(saved[0]).toEqual(fromOp("vault-dev", "github-app", GITHUB_FIELDS));
    expect(saved.slice(1)).toMatchObject([{ name: "linear-app" }, { name: "slack-app" }]);

    // A named vault skips discovery and serves every app.
    for (const name of APP_NAMES) delete process.env[name];
    process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT = "chosen";
    await run();
    expect(calls).toHaveLength(GITHUB_FIELDS.length + LINEAR_FIELDS.length + SLACK_FIELDS.length);
    expect(saved).toEqual([fromOp("chosen", "github-app", GITHUB_FIELDS), fromOp("chosen", "linear-app", LINEAR_FIELDS),
      fromOp("chosen", "slack-app", SLACK_FIELDS)]);
  });
});

describe("platform workspace record", () => {
  test("configured platform workspace and encryption key are preserved", async () => {
    const file = `${root}/acceptance.env`;
    const original = "ENCRYPTION_MASTER_KEY=keep-existing-key\nPLATFORM_ADMIN_WORKSPACE_ID=existing-workspace\n";
    await writeFile(file, original, { mode: 0o600 });
    await expect(persistWorkspace(file, "different-workspace")).rejects.toThrow(/refusing to replace/);
    expect(await readFile(file, "utf8")).toBe(original);
    await persistWorkspace(file, "existing-workspace");
    expect(await readFile(file, "utf8")).toBe(original);
    await writeFile(file, "ENCRYPTION_MASTER_KEY=keep-existing-key\n");
    await persistWorkspace(file, "new-workspace");
    expect(await readFile(file, "utf8")).toBe("ENCRYPTION_MASTER_KEY=keep-existing-key\nPLATFORM_ADMIN_WORKSPACE_ID=new-workspace\n");
  });
});

describe("task goal check", () => {
  const modelRow = { id: DECISION_ID, provider: "typesafe", model_id: "jev-latest" };

  test("the decision model is created once and its key saved once in the platform workspace", async () => {
    process.env.TYPESAFE_API_KEY = "ts_test_only";
    let created: unknown;
    let saved: unknown;
    const first = fakeRequest((method, path, body) => {
      if (method === "GET" && path === MODELS_PATH) return { models: [], next_cursor: null };
      if (method === "POST" && path === MODELS_PATH) { created = body; return { ...modelRow, request_id: "req" }; }
      if (method === "GET" && path === SECRETS_PATH) return { secrets: [] };
      if (method === "POST" && path === SECRETS_PATH) { saved = SECRET_BAG.parse(body); return {}; }
      return expect.unreachable(`unexpected ${method} ${path}`);
    });
    expect(await configureDecisions(first, FIXTURE_WORKSPACE)).toBe(DECISION_ID);
    expect(created).toMatchObject({ provider: "typesafe", model_id: "jev-latest", prices: [],
      decision: { enabled: true, profile: { api: "typesafe", endpoint: "https://api.typesafe.ai/v1/systemone",
        accepted_models: ["jev-1.14.0"], capabilities: { noul: true } } } });
    const decision = z.object({ decision: z.object({
      profile: z.object({ evaluation_digest: z.string().regex(/^[0-9a-f]{64}$/), goal: z.unknown() }),
      prices: z.array(z.object({ prompt_tokens_above: z.literal(0), output_nanos_per_mtok: z.literal("0") })).length(1),
    }) }).parse(created);
    expect(decision.decision.prices).toHaveLength(1);
    // The statements decide done, so the profile carries thresholds for waiting and continuing only.
    expect(decision.decision.profile.goal).toEqual({ questions_revision: "dt-goal-v1", statement_min_bps: 9500,
      continue_action: { probability_bps: 8000, confidence_bps: 7000 }, wait: { probability_bps: 8500, confidence_bps: 7500 } });
    expect(saved).toEqual({ name: "typesafe", data: { api_key: "ts_test_only" } });

    // A rerun reuses both: no second model, no replaced key.
    const again = fakeRequest((method, path) => {
      if (method === "GET" && path === MODELS_PATH) return { models: [modelRow], next_cursor: null };
      if (method === "GET" && path === SECRETS_PATH) return { secrets: [{ name: "typesafe" }] };
      return expect.unreachable(`a configured check must not write: ${method} ${path}`);
    });
    expect(await configureDecisions(again, FIXTURE_WORKSPACE)).toBe(DECISION_ID);
  });

  test("another platform workspace keeps its own key, and a missing key refuses before any write", async () => {
    process.env.TYPESAFE_API_KEY = "ts_test_only";
    const other = fakeRequest((method, path) => {
      if (method === "GET" && path === MODELS_PATH) return { models: [modelRow], next_cursor: null };
      return expect.unreachable(`must not touch another workspace: ${method} ${path}`);
    });
    expect(await configureDecisions(other, FIXTURE_WORKSPACE, "operator-workspace")).toBe(DECISION_ID);
    delete process.env.TYPESAFE_API_KEY;
    await expect(configureDecisions(fakeRequest(() => expect.unreachable("no key, no request")), FIXTURE_WORKSPACE))
      .rejects.toThrow(/TYPESAFE_API_KEY/);
  });
});

describe("platform model", () => {
  test("initial setup seeds Claude Haiku 5.5 with the machine's Anthropic key, and a missing key refuses before any write", async () => {
    process.env.ANTHROPIC_API_KEY = "sk-ant-test-only";
    let created: unknown;
    let saved: unknown;
    let chosen: unknown;
    const request = fakeRequest((method, path, body) => {
      if (method === "GET" && path === MODELS_PATH) return { models: [], next_cursor: null };
      if (method === "POST" && path === MODELS_PATH) { created = body; return { id: "model-row", request_id: "req" }; }
      if (method === "GET" && path === SECRETS_PATH) return { secrets: [] };
      if (method === "POST" && path === SECRETS_PATH) { saved = SECRET_BAG.parse(body); return {}; }
      if (method === "PUT" && path === PLATFORM_KEYS_PATH) { chosen = body; return {}; }
      return expect.unreachable(`unexpected ${method} ${path}`);
    });
    await configureModel(request, FIXTURE_WORKSPACE, []);
    expect(created).toMatchObject({ provider: "anthropic", model_id: "claude-haiku-5-5" });
    expect(saved).toEqual({ name: "anthropic",
      data: { provider: "anthropic", api_key: "sk-ant-test-only", model: "claude-haiku-5-5" } });
    expect(chosen).toEqual({ provider: "anthropic", source_workspace_id: FIXTURE_WORKSPACE, model: "claude-haiku-5-5" });

    delete process.env.ANTHROPIC_API_KEY;
    await expect(configureModel(fakeRequest(() => expect.unreachable("no key, no request")), FIXTURE_WORKSPACE, []))
      .rejects.toThrow(/ANTHROPIC_API_KEY/);
  });
});

describe("platform web vendor keys", () => {
  const bags = new Map<string, Record<string, string>>();
  const noOp = () => expect.unreachable("1Password must not be read");
  const request = fakeRequest((method, path, body) => {
    expect(path).toBe(SECRETS_PATH);
    if (method === "GET") return {secrets: [...bags.keys()].map(name => ({name}))};
    expect(method).toBe("POST");
    const bag = SECRET_BAG.parse(body);
    expect(bags.has(bag.name)).toBe(false);
    bags.set(bag.name, bag.data);
    return {};
  });
  beforeEach(() => {
    bags.clear();
    delete process.env.PARALLEL_API_KEY;
    delete process.env.EXA_API_KEY;
    delete process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT;
  });

  test("seeds only the platform workspace and keeps the first keys on a retry", async () => {
    const first = crypto.randomUUID();
    const second = crypto.randomUUID();
    process.env.PARALLEL_API_KEY = first;
    await configureWebVendors(request, FIXTURE_WORKSPACE, noOp);
    expect([...bags]).toEqual([["parallel", {api_key: first}]]);
    delete process.env.PARALLEL_API_KEY;
    process.env.EXA_API_KEY = second;
    await configureWebVendors(request, FIXTURE_WORKSPACE, noOp, FIXTURE_WORKSPACE);
    expect([...bags]).toEqual([["parallel", {api_key: first}], ["exa", {api_key: second}]]);
    process.env.PARALLEL_API_KEY = crypto.randomUUID();
    process.env.EXA_API_KEY = crypto.randomUUID();
    await configureWebVendors(request, FIXTURE_WORKSPACE, noOp, FIXTURE_WORKSPACE);
    expect(bags.get("parallel")).toEqual({api_key: first});
    expect(bags.get("exa")).toEqual({api_key: second});
  });

  test("on-demand acceptance reads missing vendor bags from the configured development vault", async () => {
    process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT = "ZMB_CD_DEV";
    const calls: string[][] = [];
    const read = async (args: string[]) => {
      calls.push(args);
      return `fixture-key-${calls.length}`;
    };
    await configureWebVendors(request, FIXTURE_WORKSPACE, read);
    expect(calls).toEqual([
      ["read", "--no-newline", "op://ZMB_CD_DEV/parallel/credential"],
      ["read", "--no-newline", "op://ZMB_CD_DEV/exa/credential"],
    ]);
    expect([...bags]).toEqual([["parallel", {api_key: "fixture-key-1"}], ["exa", {api_key: "fixture-key-2"}]]);
    await configureWebVendors(request, FIXTURE_WORKSPACE, noOp, FIXTURE_WORKSPACE);
  });

  test("a supplied key takes precedence and an empty vault field leaves its bag uncreated", async () => {
    process.env.PARALLEL_API_KEY = crypto.randomUUID();
    process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT = "configured-vault";
    const readEmpty = async (args: string[]) => {
      expect(args).toEqual(["read", "--no-newline", "op://configured-vault/exa/credential"]);
      return "";
    };
    await expect(configureWebVendors(request, FIXTURE_WORKSPACE, readEmpty)).rejects.toThrow(/EXA_API_KEY/);
    expect([...bags]).toEqual([["parallel", {api_key: process.env.PARALLEL_API_KEY}]]);
  });

  test("a fresh platform workspace requires Parallel and a different fixture receives neither key", async () => {
    process.env.EXA_API_KEY = crypto.randomUUID();
    await expect(configureWebVendors(request, FIXTURE_WORKSPACE, noOp)).rejects.toThrow(/PARALLEL_API_KEY/);
    expect(bags.size).toBe(0);
    await configureWebVendors(fakeRequest(() => expect.unreachable("another workspace must receive no read or write")),
      FIXTURE_WORKSPACE, noOp, "operator-workspace");
  });
});
