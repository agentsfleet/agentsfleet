import {writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {inventory} from "./manifest";
import {APPROVED_REFERENCE_COMMIT, APPROVED_REFERENCE_SHA256} from "./model";

const ROOT = resolve(import.meta.dirname, "../../../..");
const HTML = resolve(ROOT, "docs/human_app.html");
const INITIAL = resolve(import.meta.dirname, "../references/initial.json");
const MAP = resolve(import.meta.dirname, "../references/coverage-map.md");

const m = inventory(HTML);
if (m.sha256 !== APPROVED_REFERENCE_SHA256) {
  throw new Error(`Refusing to update baseline: expected ${APPROVED_REFERENCE_SHA256}, got ${m.sha256}`);
}
if (m.issues.length) {
  throw new Error("Inventory issues prevent generating baseline:\n" + m.issues.join("\n"));
}

const initialPayload = {
  commit: APPROVED_REFERENCE_COMMIT,
  sha256: m.sha256,
  fleets: m.fleets.map((f) => [f.name, f.home]),
  guffboltBuiltIns: m.toolCoverage.guffboltBuiltIns,
  placements: m.cases.map((c) => [c.home, c.section, c.group, c.position, c.route, c.title]),
};
writeFileSync(INITIAL, JSON.stringify(initialPayload, null, 2) + "\n");

const esc = (s: string) => s.replaceAll("|", "\\|").replaceAll("\n", " ").trim();
const lines: string[] = [
  "# `aft-ui-audit` Coverage Map",
  "",
  `- **Approved reference:** \`docs/human_app.html\` at commit \`${APPROVED_REFERENCE_COMMIT}\``,
  `- **Verified SHA-256:** \`${m.sha256}\``,
  `- **Sidebar fleets:** ${m.fleets.length} (${m.fleets.map((f) => `\`${f.name}\` (\`#${f.home}\`)`).join(", ")})`,
  `- **Original routes preserved:** ${m.cases.length} (zero added sidebar entries; zero repeated audit cases counted as new routes)`,
  `- **Tool walkthrough cases:** ${m.cases.filter((c) => c.walkthrough).length} across ${m.toolCoverage.walkthroughChapters.length} chapters (${m.toolCoverage.distinctVisibleTools.length} distinct visible tools + ${m.toolCoverage.restoreExamples.length} restore examples + ${m.toolCoverage.privateMemoryCases.length} private memory cases)`,
  `- **Guffbolt built-ins covered:** ${m.toolCoverage.guffboltBuiltIns.length} / ${m.toolCoverage.guffboltBuiltIns.length} (missing: ${m.toolCoverage.missingTools.length})`,
  "",
  "## Sidebar consolidation summary",
  "",
  "| Fleet | Home | Routes | Purpose |",
  "| --- | --- | ---: | --- |",
  `| Restore and verify | \`#linkwarden-restore\` | ${m.cases.filter((c) => c.home === "linkwarden-restore").length} | Long conversations, restored history, interrupted work, recovered commands, captured output, and Summary |`,
  `| Chat outcomes | \`#chat-outcomes\` | ${m.cases.filter((c) => c.home === "chat-outcomes").length} | Three-tier error model, Markdown typography, approvals, questions, cancellations, expired questions, and retries |`,
  `| Tool walkthrough | \`#tool-audit\` | ${m.cases.filter((c) => c.home === "tool-audit").length} | Continuous 77-case walkthrough across 5 chapters (63 visible tools, 10 restore examples, 4 private memory cases) + Tool catalog (\`#linkwarden-tools\`) |`,
  "",
  "## Tool walkthrough chapters (77 cases)",
  "",
  "| # | Chapter | Cases | Chapter prompt |",
  "| ---: | --- | ---: | --- |",
  ...m.toolCoverage.walkthroughChapters.map((ch, idx) => `| ${idx + 1} | ${esc(ch.name)} | ${ch.count} | ${esc(ch.request ?? "")} |`),
  "",
  "## Complete 126-route case inventory",
  "",
  "| Route | Sidebar fleet | Section / Chapter | Tool / Built-in | Prompt | Action & selector | Expected result | Evidence | Pass / Fail criteria |",
  "| --- | --- | --- | --- | --- | --- | --- | --- | --- |",
];

for (const c of m.cases) {
  const toolTag = c.tool
    ? `\`${c.tool}\`${c.guffboltBuiltIn ? " (built-in)" : ""}${c.privacyHidden ? " (private)" : ""}`
    : "—";
  const prompt = c.prompts[0] ?? c.title;
  const expected = c.expected[0] ?? c.reply ?? c.title;
  lines.push(
    `| \`#${c.route}\` | ${esc(c.fleet)} (\`#${c.home}\`) | ${esc(c.section)} | ${toolTag} | ${esc(prompt)} | ${esc(c.action)} (\`${esc(c.selector)}\`) | ${esc(expected)} | ${esc(c.evidence)} | **Pass:** ${esc(c.passCriteria)} **Fail:** ${esc(c.failCriteria)} |`,
  );
}

writeFileSync(MAP, lines.join("\n") + "\n");
console.log(`Wrote ${INITIAL} and ${MAP} (${m.cases.length} routes, ${m.toolCoverage.guffboltBuiltIns.length} built-ins)`);
