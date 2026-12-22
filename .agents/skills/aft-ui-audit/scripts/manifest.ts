import {createHash} from "node:crypto";
import {existsSync, readFileSync} from "node:fs";
import {resolve} from "node:path";
import {z} from "zod";
import {embedVerificationFixtures} from "@fixtures/fleets/prototype-data";
import {APPROVED_REFERENCE_SHA256, SIDEBAR_FLEETS} from "./model";
import initial from "../references/initial.json";

const ROOT = resolve(import.meta.dirname, "../../../..");
const CATALOG_RS = resolve(ROOT, "rustd/guffbolt/src/tools/builder/catalog.rs");
const OFFERED_TOOLS_JSON = resolve(ROOT, "rustd/crates/runner/afr_agent/tests/golden/offered_tools.json");

const Text = z.string().min(1);
const Route = Text.regex(/^[a-zA-Z0-9_-]+$/);
const Section = z.object({name: Text, cases: z.array(Route).nonempty(), request: Text.optional()});
const Fleet = z.object({name: Text, sections: z.array(Section).nonempty()});
const Receipt = z.object({fleetName: Text, name: Text, prompt: Text, reply: Text.optional()});
const Attachment = z.object({file: Text.optional(), question: Text, answer: Text}).passthrough();
const Data = z.object({
  scenarios: z.array(Fleet),
  audit: Fleet.extend({route: Route, goal: Text}),
  conversations: z.array(z.object({route: Route, name: Text, expected: Text, exercise: Text})),
  primes: z.array(
    z.object({
      name: Route,
      first_message: Text,
      follow_ups: z.array(Text),
      proves: z.array(Text),
      file_cases: z.array(Attachment).optional(),
    }),
  ),
  tracks: z.array(z.object({name: Text, id: Route, goal: Text, human: Text, evidence: Text, steps: z.array(Text).optional()})),
  catalog: z.array(Receipt),
  additional: z.array(Receipt),
  configured: z.array(Receipt),
  restore: z.array(Receipt.extend({caseId: Route})),
  preferences: z.array(Receipt),
});
type Fixtures = z.infer<typeof Data>;

type Scenario = {
  title: string;
  kind: "story" | "setup" | "track" | "receipt" | "preference";
  expected: string[];
  prompts: string[];
  files?: z.infer<typeof Attachment>[];
  instructions?: string;
  tool?: string;
  reply?: string;
  privacyHidden?: boolean;
};

export type Placement = Scenario & {
  fleet: string;
  home: string;
  route: string;
  section: string;
  group: number;
  position: number;
  walkthrough: boolean;
  chapter?: string;
  request?: string;
  guffboltBuiltIn: boolean;
  selector: string;
  action: string;
  evidence: string;
  passCriteria: string;
  failCriteria: string;
};

export type ToolCoverageSummary = {
  guffboltBuiltIns: string[];
  runnerOfferedTools: string[];
  distinctVisibleTools: string[];
  restoreExamples: string[];
  privateMemoryCases: string[];
  walkthroughChapters: {name: string; count: number; request?: string}[];
  missingTools: string[];
};

export type Manifest = {
  sha256: string;
  approvedSha256: string;
  fleets: {name: string; home: string}[];
  cases: Placement[];
  toolCoverage: ToolCoverageSummary;
  issues: string[];
};

export function digest(data: string | Buffer) {
  return createHash("sha256").update(data).digest("hex");
}

/** Extract every built-in tool declared in `const TOOLS: [BuiltIn; N]` of catalog.rs. */
export function parseGuffboltBuiltIns(source: string): string[] {
  const block = source.match(/const\s+TOOLS:\s*\[BuiltIn;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/);
  if (!block) throw new Error("Unable to locate `const TOOLS: [BuiltIn; N]` in catalog.rs");
  return [...block[1].matchAll(/over\(\s*"([^"]+)"/g)].map((m) => m[1]);
}

function readToolCatalogSources(): {builtIns: string[]; offered: string[]; missingSourceIssues: string[]} {
  const missingSourceIssues: string[] = [];
  let builtIns: string[] = [];
  let offered: string[] = [];
  if (existsSync(CATALOG_RS)) {
    builtIns = parseGuffboltBuiltIns(readFileSync(CATALOG_RS, "utf8"));
  } else {
    missingSourceIssues.push("Missing Guffbolt built-in catalog at rustd/guffbolt/src/tools/builder/catalog.rs");
  }
  if (existsSync(OFFERED_TOOLS_JSON)) {
    const parsed = z.array(z.object({name: Text})).parse(JSON.parse(readFileSync(OFFERED_TOOLS_JSON, "utf8")));
    offered = parsed.map((item) => item.name);
  } else {
    missingSourceIssues.push("Missing runner offered tool golden at rustd/crates/runner/afr_agent/tests/golden/offered_tools.json");
  }
  return {builtIns, offered, missingSourceIssues};
}

function describeCase(
  route: string,
  home: string,
  item: Scenario,
  walkthrough: boolean,
): Pick<Placement, "selector" | "action" | "evidence" | "passCriteria" | "failCriteria"> {
  if (item.privacyHidden) {
    return {
      selector: `[data-embedded-case="${route}"]`,
      action: `Open #${home}, inspect ${item.title}, verify assistant reply and zero tool disclosure`,
      evidence: `DOM text + tool-row count + dark/light screenshots for #${route}`,
      passCriteria: `Reply matches expected text; private tool name (${item.tool}), arguments, and outputs never appear in visible DOM or tool lists.`,
      failCriteria: `Private tool name, input marker, output marker, or [data-tool] row appears in visible conversation.`,
    };
  }
  if (item.kind === "receipt" && item.tool) {
    const extra = item.tool === "web_search" ? "; type 'search web' + Enter, click Replay search, follow citation" : "";
    return {
      selector: walkthrough
        ? `[data-embedded-case="${route}"] details[data-tool="${item.tool}"]`
        : `details[data-tool="${item.tool}"]`,
      action: `Open #${home}, locate #${route}, expand ${item.tool} receipt, inspect recorded input and output${extra}`,
      evidence: `Closed and open receipt screenshots + computed color/alignment/text/role capture for ${item.tool}`,
      passCriteria: `Prompt, receipt label, recorded arguments, and output match reference; visual replay separated from live execution proof.`,
      failCriteria: `Missing receipt, mismatched status/color tier, unexpandable drawer, overflow, or unverified tool claimed as live.`,
    };
  }
  if (route === "linkwarden-tools") {
    return {
      selector: "#tool-reference",
      action: "Open #tool-audit, follow Summary -> Tool catalog link to #linkwarden-tools, filter by tool name, expand Turn outcome examples",
      evidence: "Tool catalog search filter check + outcome labels + dark/light screenshots",
      passCriteria: "Search filters tools accurately; outcome examples render Waiting, Sleeping, Recorded, Timer, Subagent, and The run expired.",
      failCriteria: "Tool catalog unreachable from Summary, broken search filter, or missing outcome copy.",
    };
  }
  if (item.kind === "setup" || item.kind === "track") {
    return {
      selector: `[data-embedded-case="${route}"]`,
      action: `Open #${home}, expand section, inspect exercise prompts, human checkpoint, and evidence checklist`,
      evidence: `Reference structure verified; live execution requires authorized workspace + matching events (otherwise BLOCKED/UNVERIFIED)`,
      passCriteria: `Prompts, human checkpoint, and evidence items match reference; live proof recorded only after actual side effects.`,
      failCriteria: `Missing prompt/evidence item, or live outcome claimed from static fixture replay.`,
    };
  }
  return {
    selector: route === home ? "#transcript" : `[data-embedded-case="${route}"]`,
    action: `Open #${home}, expand section (if embedded) and inspect ${item.title} across desktop/mobile dark/light themes`,
    evidence: `DOM assertions + dark/light screenshots + style/overflow checks for #${route}`,
    passCriteria: `Expected copy, semantic tier colors (amber attention, red latest terminal failure, muted retried row), and focus/draft behavior hold.`,
    failCriteria: `Wrong error tier color, red styling on recovered calls, lost draft/focus, broken Markdown, or horizontal overflow.`,
  };
}

export function inventory(file: string): Manifest {
  const html = readFileSync(file, "utf8");
  const raw = html.match(/<script type="application\/json" id="fleet-verification-fixtures">([\s\S]*?)<\/script>/)?.[1];
  if (!raw) throw new Error("Missing fleet-verification-fixtures");
  const data = Data.parse(JSON.parse(raw));
  const scenarios = indexCases(data);
  const issues: string[] = [];

  const {builtIns, offered, missingSourceIssues} = readToolCatalogSources();
  issues.push(...missingSourceIssues);
  const builtInSet = new Set(builtIns);

  const distinctVisibleTools = [
    ...new Set([...data.catalog, ...data.additional, ...data.configured].map((item) => item.name)),
  ].sort();
  const restoreExamples = data.restore.map((item) => item.caseId);
  const privateMemoryCases = data.preferences.map((item) => item.name);
  const coveredTools = new Set([...distinctVisibleTools, ...privateMemoryCases]);

  const missingTools = [...new Set([...builtIns, ...offered])].filter((name) => !coveredTools.has(name)).sort();
  for (const name of missingTools) issues.push(`Missing audit coverage for tool ${name}`);

  const auditRoutes = data.audit.sections.flatMap((section) => section.cases);
  const auditSet = new Set(auditRoutes);
  if (auditSet.size !== auditRoutes.length) issues.push("Duplicate case inside Tool walkthrough chapters");

  // Consolidate all 126 original routes onto the exact 3 approved sidebar fleets
  // without adding sidebar entries or counting repeated audit cases as new routes.
  const restoreSections: {name: string; cases: string[]}[] = [];
  const outcomeSections: {name: string; cases: string[]}[] = [];
  const primarySeen = new Set<string>();

  for (const source of data.scenarios) {
    for (const sec of source.sections) {
      for (const route of sec.cases) {
        if (primarySeen.has(route)) issues.push(`Duplicate original route #${route}`);
        primarySeen.add(route);
      }
      const nonAudit = sec.cases.filter((route) => !auditSet.has(route) && route !== "linkwarden-tools");
      if (!nonAudit.length) continue;
      if (sec.name === "Chat states") outcomeSections.push({name: sec.name, cases: nonAudit});
      else restoreSections.push({name: sec.name, cases: nonAudit});
    }
  }

  for (const route of auditRoutes) {
    if (!primarySeen.has(route)) issues.push(`Walkthrough case #${route} is missing from primary scenarios`);
  }
  for (const route of scenarios.keys()) {
    if (!primarySeen.has(route)) issues.push(`Unassigned fixture #${route}`);
  }

  const cases: Placement[] = [];
  const pushGroup = (
    fleet: string,
    home: string,
    section: string,
    group: number,
    routes: string[],
    walkthrough: boolean,
    request?: string,
  ) => {
    routes.forEach((route, position) => {
      const item = scenarios.get(route);
      if (!item) throw new Error(`Missing fixture for #${route}`);
      const meta = describeCase(route, home, item, walkthrough);
      cases.push({
        ...item,
        ...meta,
        fleet,
        home,
        route,
        section,
        group,
        position,
        walkthrough,
        chapter: walkthrough ? section : undefined,
        request,
        guffboltBuiltIn: Boolean(item.tool && builtInSet.has(item.tool)),
      });
    });
  };

  restoreSections.forEach((sec, group) =>
    pushGroup("Restore and verify", "linkwarden-restore", sec.name, group, sec.cases, false),
  );
  outcomeSections.forEach((sec, group) =>
    pushGroup("Chat outcomes", "chat-outcomes", sec.name, group, sec.cases, false),
  );
  data.audit.sections.forEach((sec, group) =>
    pushGroup("Tool walkthrough", data.audit.route, sec.name, group, sec.cases, true, sec.request),
  );
  if (primarySeen.has("linkwarden-tools")) {
    pushGroup("Tool walkthrough", data.audit.route, "Tool catalog", data.audit.sections.length, ["linkwarden-tools"], false);
  }

  const fleets = SIDEBAR_FLEETS.map((f) => ({name: f.name, home: f.home}));
  if (embedVerificationFixtures(html) !== html) {
    issues.push("Embedded data differs from tests/fixtures/fleets and fleet-tool-cases.json");
  }

  const toolCoverage: ToolCoverageSummary = {
    guffboltBuiltIns: builtIns,
    runnerOfferedTools: offered,
    distinctVisibleTools,
    restoreExamples,
    privateMemoryCases,
    walkthroughChapters: data.audit.sections.map((s) => ({name: s.name, count: s.cases.length, request: s.request})),
    missingTools,
  };

  return {
    sha256: digest(html),
    approvedSha256: APPROVED_REFERENCE_SHA256,
    fleets,
    cases,
    toolCoverage,
    issues,
  };
}

function indexCases(data: Fixtures) {
  const cases = new Map<string, Scenario>();
  function add(route: string, item: Scenario) {
    if (cases.has(route)) throw new Error(`Duplicate fixture #${route}`);
    cases.set(route, item);
  }
  for (const item of data.conversations) {
    add(item.route, {
      title: item.name,
      kind: "story",
      prompts: [],
      expected: [item.expected],
      instructions: item.exercise,
    });
  }
  for (const item of data.primes) {
    add(item.name, {
      title: item.name,
      kind: "setup",
      expected: item.proves,
      files: item.file_cases,
      prompts: [item.first_message, ...item.follow_ups],
    });
  }
  for (const item of data.tracks) {
    add("hitl-" + item.id.toLowerCase(), {
      title: item.name,
      kind: "track",
      prompts: [item.goal],
      expected: [item.evidence, item.human, ...(item.steps ?? [])],
      instructions: item.human,
    });
  }
  function receipt(item: z.infer<typeof Receipt>, route: string, privacyHidden = false) {
    add(route, {
      title: item.fleetName,
      kind: privacyHidden ? "preference" : "receipt",
      tool: item.name,
      reply: item.reply,
      privacyHidden,
      prompts: [item.prompt],
      expected: item.reply ? [item.reply] : [],
    });
  }
  for (const item of [...data.catalog, ...data.additional, ...data.configured]) receipt(item, "tool-" + item.name);
  for (const item of data.restore) receipt(item, item.caseId);
  data.preferences.forEach((item, i) => receipt(item, "preference-" + (i + 1), true));
  return cases;
}

export function select(manifest: Manifest, fleet?: string, route?: string) {
  const rows = manifest.cases.filter(
    (c) => (fleet === undefined || c.fleet === fleet) && (route === undefined || c.route === route.replace(/^#/, "")),
  );
  if (!rows.length) throw new Error("No exact fleet and case match. Check the sidebar name and case hash.");
  return rows;
}

export function changes(current: Manifest, previous?: Manifest) {
  const old = previous?.cases.map((c) => [c.home, c.section, c.group, c.position, c.route, c.title]) ?? initial.placements;
  const expected = previous?.fleets.map((f) => [f.name, f.home]) ?? initial.fleets;
  const expectedSha = previous?.sha256 ?? initial.sha256;
  const notes: string[] = [];

  if (current.sha256 !== expectedSha) {
    notes.push(`Reference SHA-256 drift: expected ${expectedSha}, observed ${current.sha256}`);
  }
  if (!previous && current.sha256 !== APPROVED_REFERENCE_SHA256) {
    notes.push(`Reference does not match approved commit baseline ${APPROVED_REFERENCE_SHA256}`);
  }
  for (const [i, [name, home]] of expected.entries()) {
    const item = current.fleets.find((f) => f.home === home);
    if (!item) notes.push(`Missing fleet ${name} #${home}`);
    else if (item.name !== name) notes.push(`Renamed fleet #${home} from ${name} to ${item.name}`);
    else if (item !== current.fleets[i]) notes.push(`Moved fleet #${home}`);
  }
  for (const f of current.fleets) {
    if (!expected.some(([, home]) => home === f.home)) notes.push(`New fleet ${f.name}`);
  }
  const remaining = [...current.cases];
  for (const [home, section, group, position, route, title] of old) {
    const index = remaining.findIndex((c) => c.home === home && c.route === route);
    if (index === -1) {
      notes.push(`Missing ${home}/${route}`);
      continue;
    }
    const [item] = remaining.splice(index, 1);
    if (title !== item.title) notes.push(`Renamed ${home}/${route} from ${title} to ${item.title}`);
    if (section !== item.section || group !== item.group || position !== item.position) {
      notes.push(`Moved ${home}/${route} to ${item.section}`);
    }
  }
  for (const item of remaining) notes.push(`New case ${item.home}/${item.route}`);
  return notes;
}
