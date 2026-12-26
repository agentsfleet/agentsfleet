import type { Limit } from "./limits.ts";
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { disagreements, marked, spellings, uncheckedTextRoutes, unmarkedText, written } from "./limits.ts";

const PAGE = "| Row | Limit | Value | Source |\n| CH01 | Sends | 5 min | old |\n| EX01 | A host's own | 100 s | its page |";
const limit = (changed: Partial<Limit> = {}): Limit =>
  ({ file: "rustd/crates/daemon/afd_a/src/lib.rs", line: 2, rows: ["CH01"], name: "SEND_TIMEOUT", value: "Duration::from_secs(300)", ...changed });

const scratch = mkdtempSync(join(tmpdir(), "limits-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

function tree(files: Record<string, string>): string {
  const root = mkdtempSync(join(scratch, "tree-"));
  for (const [file, source] of Object.entries(files)) {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), source);
  }
  return root;
}

describe("marked", () => {
  test("reads the constant, rule, default or schema under each mark", () => {
    const { limits, stray } = marked(tree({
      "rustd/a.rs": `// limit: CH01, DT02
/// How long.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
// not a limit: a unit
const DAY: Duration = Duration::from_hours(24);
struct Asked {
    // limit: CH03
    #[garde(range(min = 1, max = 60))]
    sends: u8,
}
impl Default for Asked {
    fn default() -> Self {
        Self {
            // limit: CH04
            sends: 5,
        }
    }
}
`,
      "cli/src/a.ts": "// limit: CL01\nexport const WAIT_MS = 2 * 1_000;\n// limit: CL02\nconst page = z.object({ rows: z.array(row).max(50) });\n",
      "ui/packages/app/a.ts": "",
    }));
    expect(limits.map(({ line, rows, name, value }) => [line, rows.join(), name, value])).toEqual([
      [2, "CL01", "WAIT_MS", "2 * 1_000"],
      [4, "CL02", "page", ".max(50)"],
      [3, "CH01,DT02", "SEND_TIMEOUT", "Duration::from_secs(5)"],
      [9, "CH03", "sends", "range(min = 1, max = 60)"],
      [15, "CH04", "sends", "5"],
    ]);
    expect(stray).toEqual([]);
  });

  test("names a mark that stands above nothing", () => {
    const { stray } = marked(tree({ "rustd/a.rs": "// limit: CH01\nfn go() {}\n", "cli/src/a.ts": "", "ui/packages/app/a.ts": "" }));
    expect(stray).toEqual(["rustd/a.rs:1: this mark stands above no constant, rule or default"]);
  });
});

describe("the page", () => {
  test("gets each row's constants, values and files, and keeps an outside row", () => {
    const page = written(PAGE, [limit(), limit({ name: "NEXT", value: "a | b" }), limit({ file: "cli/src/a.ts", name: "OTHER" })]);
    expect(page).toContain("| CH01 | Sends | 5 min | `SEND_TIMEOUT` = `Duration::from_secs(300)`, `NEXT` = `a \\| b` in `afd_a/src/lib.rs`<br>`OTHER` = `Duration::from_secs(300)` in `cli/src/a.ts` |");
    expect(page).toContain("| 100 s | its page |");
    expect(written(page, [limit()])).toBe(written(PAGE, [limit()]));
  });

  test("agrees when each row says its number", () => {
    expect(disagreements([limit()], PAGE)).toEqual([]);
  });

  test("names a missing row, a row with no mark and a number the row does not say", () => {
    expect(disagreements([limit({ rows: ["ZZ09"] })], PAGE)).toEqual([
      "rustd/crates/daemon/afd_a/src/lib.rs:2 SEND_TIMEOUT = Duration::from_secs(300): the page has no row ZZ09",
      "row CH01: no number in the code is marked with it",
    ]);
    expect(disagreements([limit({ value: "Duration::from_secs(60)" })], PAGE)).toHaveLength(1);
    expect(disagreements([limit({ value: "Duration::from_mins(15)" })], PAGE)).toHaveLength(1);
  });

  test("rejects a bare count matching a scaled unit like 64 inside 64 MiB", () => {
    const page = "| Row | Limit | Value | Source |\n| RN17 | Queue | 64 MiB of work | old |";
    expect(disagreements([limit({ rows: ["RN17"], name: "WORK_REQUESTS", value: "64" })], page)).toHaveLength(1);
    const fixed = "| Row | Limit | Value | Source |\n| RN17 | Queue | 64 MiB of work; 64 work requests | old |";
    expect(disagreements([limit({ rows: ["RN17"], name: "WORK_REQUESTS", value: "64" })], fixed)).toEqual([]);
  });

  test("knows how a person writes a number", () => {
    expect(spellings("8 * 1024 * 1024")).toContain("8 MiB");
    expect(spellings("30_000")).toContain("30 s");
    expect(spellings('"2000ms"')).toContain("2 s");
    expect(spellings("std::time::Duration::from_mins(90)")).toContain("1.5 h");
    expect(spellings("0.90")).toContain("90 percent");
    expect(spellings("90", "COMPACT_PERCENT")).toContain("90 percent");
    expect(spellings("7", "RETENTION_DAYS")).toContain("7 day");
    expect(spellings("6", "JWKS_HOURS")).toContain("6 h");
    expect(spellings("15", "IDLE_MINUTES")).toContain("15 min");
    expect(spellings("512", "EDGE_KIB")).toContain("512 KiB");
    expect(spellings("64", "FRAME_MIB")).toContain("64 MiB");
    expect(spellings("16", "SAVE_GIB")).toContain("16 GiB");
    expect(spellings("range(min = 1, max = 3600)")).toContain("3,600");
    expect(spellings(".max(50)")).toContain("50");
    expect(spellings("OTHER * 2")).toEqual([]);
  });
});

describe("unmarkedText", () => {
  test("asks for a mark in SQL and for the key of a deployed setting", () => {
    const sql = "SELECT 1 LIMIT 1;\n-- LIMIT 99\nSELECT 2 LIMIT 64;\n-- limit: DM05\nSELECT 3 LIMIT 65;\nCHECK (n <= 20971520)";
    expect(unmarkedText("rustd/a.sql", sql, PAGE).map((line) => line.split(":")[1])).toEqual(["3 SELECT 2 LIMIT 64;", "6 CHECK (n <= 20971520)"]);
    const toml = '[server]\nmax_sends = 9 # a\nmemory = "512 MB"\nport = 80\nname = "x"\n# limit: DP01\nkill_timeout = "30s"\n';
    expect(unmarkedText("deploy/fly/a/fly.toml", toml, PAGE)).toHaveLength(2);
    expect(unmarkedText("deploy/fly/a/fly.toml", toml, `${PAGE}\n\`[server] max_sends\` \`memory\``)).toEqual([]);
    const yaml = "processors:\n  memory_limiter:\n    limit_mib: 200\n    timeout: '30s'\n    endpoint: 127.0.0.1:4318\n    flow: { retries: 5 }\n";
    expect(unmarkedText("deploy/baremetal/otelcol-runner.yml", yaml, PAGE)).toHaveLength(3);
    expect(unmarkedText("deploy/baremetal/otelcol-runner.yml", yaml, `${PAGE}\n\`limit_mib\` \`timeout\` \`retries\``)).toEqual([]);
    const svc = "[Service]\nMemoryMax=256M\nRuntimeDirectoryMode=0755\nRestartPreventExitStatus=77\n";
    expect(unmarkedText("deploy/baremetal/otelcol-runner.service", svc, PAGE)).toHaveLength(1);
    expect(unmarkedText("deploy/baremetal/otelcol-runner.service", svc, `${PAGE}\n\`MemoryMax\``)).toEqual([]);
  });
});

describe("uncheckedTextRoutes", () => {
  test("checks direct, dive, MAX_DATA_BYTES, content(), macro paths, helpers, disable(), IntoParams, and missing dirs", () => {
    expect(uncheckedTextRoutes(tree({}))).toEqual([expect.stringContaining("tenant routes file is missing")]);
    const root = tree({
      "rustd/crates/daemon/afd_api_wire/src/demo.rs": [
        "#[derive(IntoParams)]\npub struct QueryOnly {\n    #[garde(length(chars, max = TEXT_MAX_CHARS))]\n    pub q: String,\n}",
        "pub struct Inner {\n    #[garde(length(chars, max = TEXT_MAX_CHARS))]\n    pub body: String,\n}",
        "pub struct Wrapped {\n    #[garde(dive)]\n    pub inner: Inner,\n}",
        "pub struct SecretReq {\n    #[garde(length(bytes, max = MAX_DATA_BYTES))]\n    pub data: String,\n}",
      ].join("\n"),
      "rustd/crates/daemon/afd_api_wire/src/demo_tests.rs": "pub struct IgnoredTest {\n    #[garde(length(chars, max = TEXT_MAX_CHARS))]\n    pub body: String,\n}\n",
      "rustd/crates/daemon/afd_cron/src/lib.rs": "",
      "rustd/crates/daemon/afd_vault/src/lib.rs": "",
      "rustd/crates/protocol/af_wire/src/lib.rs": "",
      "rustd/crates/daemon/afd_http/src/route/tenant.rs": 'impl TenantRoute { pub const ALL: &\'static [Self] = &[Self::Demo, Self::Safe, Self::Query]; fn meta(self) { match self { Self::Demo => ("/v1/tenants/me/demo", s), Self::Safe => ("/v1/tenants/me/safe", s), Self::Query => ("/v1/tenants/me/q", s) } } }\n',
      "rustd/crates/daemon/afd_http/src/route/workspace.rs": 'impl WorkspaceRoute { pub const ALL: &\'static [Self] = &[Self::Uploads]; fn template(self) { match self { Self::Uploads => workspace_path!("/uploads") } } }\n',
      "rustd/crates/daemon/afd_http/src/route/fleet.rs": 'impl FleetRoute { pub const ALL: &\'static [Self] = &[Self::Note]; fn template(self) { match self { Self::Note => {\n fleet_path!("/note")\n} } } }\n',
      "rustd/crates/daemon/afd_http/src/route/app.rs": 'impl AppRoute { pub const ALL: &\'static [Self] = &[Self::Hook]; fn meta(self) { match self { Self::Hook => (Guard::Bearer, tenant_path!("/hook"), s) } } }\n',
      "rustd/crates/daemon/afd_api_tenant/src/handler/demo.rs": [
        '#[cfg_attr(feature = "openapi", utoipa::path(post, path = "/v1/tenants/me/demo", request_body = Wrapped, responses()))]\npub async fn create() {}',
        '#[cfg_attr(feature = "openapi", utoipa::path(post, path = "/v1/tenants/me/safe", request_body = SecretReq, responses()))]\npub async fn safe() {}',
        '#[cfg_attr(feature = "openapi", utoipa::path(post, path = "/v1/tenants/me/q", request_body = QueryOnly, responses()))]\npub async fn q() {}',
        '#[cfg_attr(feature = "openapi", utoipa::path(post, path = "/v1/workspaces/{workspace_id}/uploads", request_body(content((Inner = "application/json"))), responses()))]\npub async fn up() {}',
        '#[cfg_attr(feature = "openapi", utoipa::path(post, path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/note", request_body = Inner, responses()))]\npub async fn note() {}',
      ].join("\n"),
      "rustd/crates/daemon/afd_api_tenant/src/lib.rs": [
        "fn note_route<D>() -> MethodRouter<D> { reading(post(note), TEXT_BODY_BYTES_MAX) }",
        "pub fn routes() { match verb {",
        "    TenantRoute::Demo => Some(post(demo::create)),",
        "    TenantRoute::Safe => Some(reading(post(demo::safe), TEXT_BODY_BYTES_MAX)),",
        "    TenantRoute::Query => Some(post(demo::q)),",
        "    WorkspaceRoute::Uploads => Some(post(demo::up).layer(DefaultBodyLimit::disable())),",
        "    FleetRoute::Note => Some(note_route()),",
        "} }",
      ].join("\n"),
    });
    expect(uncheckedTextRoutes(root)).toEqual([
      "TenantRoute::Demo handles Wrapped (TEXT_MAX_CHARS) without reading(..., TEXT_BODY_BYTES_MAX)",
    ]);
  });
});
