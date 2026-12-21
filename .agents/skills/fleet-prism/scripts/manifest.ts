import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";
import {z} from "zod";
import {embedVerificationFixtures} from "@fixtures/fleets/prototype-data";
import initial from "../references/initial.json";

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
};
export type Placement = Scenario & {
  fleet: string;
  home: string;
  route: string;
  section: string;
  group: number;
  position: number;
  audit: boolean;
  request?: string;
};
export type Manifest = {sha256: string; fleets: {name: string; home: string}[]; cases: Placement[]; issues: string[]};

export function digest(data: string | Buffer) {
  return createHash("sha256").update(data).digest("hex");
}

export function inventory(file: string): Manifest {
  const html = readFileSync(file, "utf8");
  const raw = html.match(/<script type="application\/json" id="fleet-verification-fixtures">([\s\S]*?)<\/script>/)?.[1];
  if (!raw) throw new Error("Missing fleet-verification-fixtures");
  const data = Data.parse(JSON.parse(raw));
  const scenarios = indexCases(data);
  const cases: Placement[] = [];
  const issues: string[] = [];
  const primary = new Set<string>();
  const teams = [...data.scenarios, data.audit];
  const fleets = teams.map((team, index) => {
    const audit = index === teams.length - 1;
    const home = audit ? data.audit.route : team.sections[0].cases[0];
    team.sections.forEach(({name, cases: routes, request}, group) =>
      routes.forEach((route, position) => {
        const item = scenarios.get(route);
        if (!item) throw new Error(`Missing fixture for #${route}`);
        if (audit && !primary.has(route)) issues.push(`Audit case without an owner #${route}`);
        if (!audit && primary.has(route)) issues.push(`Duplicate owner for #${route}`);
        if (!audit) primary.add(route);
        cases.push({...item, fleet: team.name, home, section: name, group, position, route, audit, request});
      }),
    );
    return {name: team.name, home};
  });
  for (const key of scenarios.keys()) if (!primary.has(key)) issues.push(`Unassigned case #${key}`);
  for (const key of ["name", "home"] as const) {
    if (new Set(fleets.map((f) => f[key])).size !== fleets.length) issues.push(`Duplicate fleet ${key}`);
  }
  if (embedVerificationFixtures(html) !== html)
    issues.push("Embedded data differs from tests/fixtures/fleets and fleet-tool-cases.json");
  return {sha256: digest(html), fleets, cases, issues};
}

function indexCases(data: Fixtures) {
  const cases = new Map<string, Scenario>();
  function add(route: string, item: Scenario) {
    if (cases.has(route)) throw new Error(`Duplicate fixture #${route}`);
    cases.set(route, item);
  }
  for (const item of data.conversations)
    add(item.route, {title: item.name, kind: "story", prompts: [], expected: [item.expected], instructions: item.exercise});
  for (const item of data.primes)
    add(item.name, {
      title: item.name,
      kind: "setup",
      expected: item.proves,
      files: item.file_cases,
      prompts: [item.first_message, ...item.follow_ups],
    });
  for (const item of data.tracks)
    add("hitl-" + item.id.toLowerCase(), {
      title: item.name,
      kind: "track",
      prompts: [item.goal],
      expected: [item.evidence, item.human, ...(item.steps ?? [])],
      instructions: item.human,
    });
  function receipt(item: z.infer<typeof Receipt>, route: string) {
    add(route, {
      title: item.fleetName,
      kind: item.reply ? "preference" : "receipt",
      tool: item.name,
      reply: item.reply,
      prompts: [item.prompt],
      expected: item.reply ? [item.reply] : [],
    });
  }
  for (const item of [...data.catalog, ...data.additional, ...data.configured]) receipt(item, "tool-" + item.name);
  for (const item of data.restore) receipt(item, item.caseId);
  data.preferences.forEach((item, i) => receipt(item, "preference-" + (i + 1)));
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
  const notes: string[] = [];
  if (current.sha256 !== (previous?.sha256 ?? initial.sha256)) notes.push("Reference SHA-256 changed");
  for (const [i, [name, home]] of expected.entries()) {
    const item = current.fleets.find((f) => f.home === home);
    if (!item) notes.push(`Missing fleet ${name} #${home}`);
    else if (item.name !== name) notes.push(`Renamed fleet #${home} from ${name} to ${item.name}`);
    else if (item !== current.fleets[i]) notes.push(`Moved fleet #${home}`);
  }
  for (const f of current.fleets) if (!expected.some(([, home]) => home === f.home)) notes.push(`New fleet ${f.name}`);
  const remaining = [...current.cases];
  for (const [home, section, group, position, route, title] of old) {
    const index = remaining.findIndex((c) => c.home === home && c.route === route);
    if (index === -1) {
      notes.push(`Missing ${home}/${route}`);
      continue;
    }
    const [item] = remaining.splice(index, 1);
    if (title !== item.title) notes.push(`Renamed ${home}/${route} from ${title} to ${item.title}`);
    if (section !== item.section || group !== item.group || position !== item.position)
      notes.push(`Moved ${home}/${route} to ${item.section}`);
  }
  for (const item of remaining) notes.push(`New case ${item.home}/${item.route}`);
  return notes;
}
