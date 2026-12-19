import tools from "../fleet-tool-cases.json";
import conversations from "./hitl/conversations.json";
import scenarios from "./hitl/scenarios.json";
import toolAudit from "./hitl/tool-audit.json";
import tracks from "./hitl/tracks.json";
import { readPrimeFleets } from "./prime-fleet";

const primes = readPrimeFleets().map(({name, first_message, follow_ups, file_cases, proves}) =>
  ({name, first_message, follow_ups, file_cases, proves}));
const catalog = tools.catalog.map(({name, fleetName, prompt}) => ({name, fleetName, prompt}));
const receipts = new Set([
  ...[...tools.catalog, ...tools.additional, ...tools.configured].map(tool => "tool-" + tool.name),
  ...tools.restore.map(tool => tool.caseId),
  ...tools.preferences.map((_, index) => "preference-" + (index + 1)),
]);
const scenariosByHome = new Map(scenarios.map(fleet => [fleet.sections[0]?.cases[0], fleet]));
const audit = {
  route: toolAudit.route, name: toolAudit.name, goal: toolAudit.goal,
  sections: toolAudit.stages.map(stage => ({
    name: stage.name,
    request: stage.request,
    cases: stage.fleets.flatMap(home => {
      const fleet = scenariosByHome.get(home);
      if (!fleet) throw new Error(`Missing tool audit fleet: ${home}`);
      return fleet.sections.flatMap(section => section.cases).filter(route => receipts.has(route));
    }),
  })),
};
const audited = audit.sections.flatMap(section => section.cases);
if (audited.length !== receipts.size || new Set(audited).size !== receipts.size)
  throw new Error("Each tool and privacy receipt must appear once in the release tool audit");
/** Inline JSON lets the HTML open directly from disk. */
export function embedVerificationFixtures(source: string): string {
  const section = /(<script type="application\/json" id="fleet-verification-fixtures">)[\s\S]*?(<\/script>)/u;
  if (!section.test(source)) throw new Error("Missing fleet verification data in human_app.html");
  const data = JSON.stringify({primes, tracks, conversations, scenarios, audit, catalog, additional: tools.additional,
    configured: tools.configured, restore: tools.restore, preferences: tools.preferences}, null, 2).replaceAll("<", "\\u003c");
  return source.replace(section, (_, open, close) => open + "\n" + data + "\n" + close);
}
