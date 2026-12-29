import type {Colors, Theme} from "./model";
import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {z} from "zod";
import {embedVerificationFixtures} from "@fixtures/fleets/prototype-data";
import {readScenarios, type Scenario} from "./fixtures";
import {readPage, type PageCase, type PageFleet} from "./page";

const ROOT = resolve(import.meta.dirname, "../../../..");
const CATALOG_RS = resolve(ROOT, "rustd/guffbolt/src/tools/builder/catalog.rs");
const OFFERED_TOOLS_JSON = resolve(ROOT, "rustd/crates/runner/afr_agent/tests/golden/offered_tools.json");

export type Placement = Scenario & {
  fleet: string;
  home: string;
  route: string;
  section: string;
  group: number;
  position: number;
  /** The case is one turn of a continuous walkthrough, not a page of its own. */
  walkthrough: boolean;
};

export type ToolCoverage = {
  /** Every tool the product ships, read from its source. */
  shipped: string[];
  visible: string[];
  private: string[];
  missing: string[];
};

export type Manifest = {
  sha256: string;
  fleets: {name: string; home: string}[];
  colors: Record<Theme, Colors>;
  cases: Placement[];
  tools: ToolCoverage;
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

function shippedTools(): string[] {
  const offered = z.array(z.object({name: z.string().min(1)})).parse(JSON.parse(readFileSync(OFFERED_TOOLS_JSON, "utf8")));
  return [...new Set([...parseGuffboltBuiltIns(readFileSync(CATALOG_RS, "utf8")), ...offered.map((item) => item.name)])].sort();
}

/** A shipped tool counts as covered only by an example a person can reach on the page. */
export function coverage(shipped: string[], cases: Pick<Placement, "tool" | "privacyHidden">[]): ToolCoverage {
  const named = (hidden: boolean) =>
    [...new Set(cases.flatMap((c) => (c.tool && !!c.privacyHidden === hidden ? [c.tool] : [])))].sort();
  const visible = named(false), hidden = named(true);
  return {shipped, visible, private: hidden, missing: shipped.filter((name) => !visible.includes(name) && !hidden.includes(name))};
}

/** Every example in the order the page shows it: the fleet's own conversation, its sections, then its Summary links. */
function placements(fleet: PageFleet, scenarios: Map<string, Scenario>, homes: ReadonlySet<string>) {
  const home = scenarios.get(fleet.home);
  const own = home ? [{route: fleet.home, title: home.title}] : [];
  const shown = new Set([...own, ...fleet.sections.flatMap((section) => section.cases)].map((c) => c.route));
  // A Summary link to another sidebar fleet opens its conversation there.
  const linked = fleet.links.flatMap(({route}) => {
    if (homes.has(route)) return [];
    const scenario = scenarios.get(route);
    return scenario && !shown.has(route) ? [{route, title: scenario.title}] : [];
  });
  const groups: {name: string; walkthrough: boolean; cases: PageCase[]}[] = [
    ...(own.length ? [{name: "Conversation", walkthrough: false, cases: own}] : []),
    ...fleet.sections,
    ...(linked.length ? [{name: "Summary", walkthrough: false, cases: linked}] : []),
  ];
  return groups.flatMap(({name, walkthrough, cases}, group) =>
    cases.map((c, position) => ({...c, fleet: fleet.name, home: fleet.home, section: name, group, position, walkthrough})));
}

export async function inventory(file: string): Promise<Manifest> {
  const html = readFileSync(file, "utf8");
  const scenarios = readScenarios(html);
  const page = await readPage(file);
  const issues: string[] = [];
  const cases: Placement[] = [];
  const reached = new Set<string>();
  const homes = new Set(page.fleets.map((fleet) => fleet.home));
  for (const placed of page.fleets.flatMap((fleet) => placements(fleet, scenarios, homes))) {
    const item = scenarios.get(placed.route);
    if (!item) {
      issues.push(`#${placed.route} in ${placed.fleet} has no recorded example`);
      continue;
    }
    if (reached.has(placed.route)) issues.push(`#${placed.route} appears more than once`);
    if (item.title !== placed.title) issues.push(`#${placed.route} is titled ${placed.title}, but its example is ${item.title}`);
    reached.add(placed.route);
    cases.push({...item, ...placed});
  }
  for (const route of scenarios.keys()) {
    if (!reached.has(route)) issues.push(`No fleet on the page reaches #${route}`);
  }
  const tools = coverage(shippedTools(), cases);
  for (const name of tools.missing) issues.push(`Missing audit coverage for tool ${name}`);
  if (embedVerificationFixtures(html) !== html) {
    issues.push("Embedded data differs from tests/fixtures/fleets and fleet-tool-cases.json");
  }
  return {
    sha256: digest(html),
    fleets: page.fleets.map(({name, home}) => ({name, home})),
    colors: page.colors,
    cases,
    tools,
    issues,
  };
}

export function select(manifest: Manifest, fleet?: string, route?: string) {
  const rows = manifest.cases.filter(
    (c) => (fleet === undefined || c.fleet === fleet) && (route === undefined || c.route === route.replace(/^#/, "")),
  );
  if (!rows.length) throw new Error("No exact fleet and case match. Check the sidebar name and case hash.");
  return rows;
}

/** What moved since a run a person named with `--baseline`. */
export function changes(current: Manifest, previous: Manifest) {
  const notes: string[] = [];
  if (current.sha256 !== previous.sha256) notes.push("The reference page changed since the baseline");
  for (const [i, {name, home}] of previous.fleets.entries()) {
    const item = current.fleets.find((f) => f.home === home);
    if (!item) notes.push(`Missing fleet ${name} #${home}`);
    else if (item.name !== name) notes.push(`Renamed fleet #${home} from ${name} to ${item.name}`);
    else if (item !== current.fleets[i]) notes.push(`Moved fleet #${home}`);
  }
  for (const f of current.fleets) {
    if (!previous.fleets.some(({home}) => home === f.home)) notes.push(`New fleet ${f.name}`);
  }
  const remaining = [...current.cases];
  for (const {home, section, group, position, route, title} of previous.cases) {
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
