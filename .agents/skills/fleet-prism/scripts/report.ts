import type {Options, Result, Status, differences} from "./model";
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {pathToFileURL} from "node:url";

const states: Status[] = ["FAIL", "BLOCKED", "UNMAPPED", "MANUAL", "PASS"];
const escape = (v: unknown) =>
  String(v).replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
function csv(value: string | number) {
  const text = String(value);
  return '"' + (/^\s*[=+@-]/.test(text) ? "'" : "") + text.replaceAll('"', '""') + '"';
}
const navigation = (r: Result) => r.state === "navigation" || r.state === "sidebar";
const severity = (r: Result) => (r.status === "FAIL" ? "high" : r.status === "PASS" ? "none" : "review");
const images = (r: Result) =>
  [
    ["Reference", r.reference?.image],
    ["Application", r.actual?.image],
    ["Difference", r.diff],
    ["Since baseline", r.previousDiff],
  ]
    .filter(([, file]) => file)
    .map(([name, file]) => `<a href="${escape(file)}">${name}<img loading="lazy" alt="${name}" src="${escape(file)}"></a>`)
    .join("");

function entry(options: Options, r: Result) {
  const c = options.selected.find((row) => row.home === r.home && row.route === r.route);
  const expected = navigation(r)
    ? "Check names, order, keyboard navigation and draft preservation."
    : c?.expected.join(" · ") || c?.prompts[0] || r.title;
  const hash = c?.audit ? r.home : r.route;
  const to = pathToFileURL(options.reference).href + "#" + hash;
  const step = `--fleet ${JSON.stringify(r.fleet)} --case ${r.route} --width ${r.width} --theme ${r.theme}`;
  const layout =
    r.actual && r.reference
      ? `${r.reference.width} × ${r.reference.height} → ${r.actual.width} × ${r.actual.height} · ${r.pixels ?? "?"} pixels differ`
      : "";
  const details = `${r.reason || "Checked"}\n${layout}`;
  return `<details data-status="${r.status}"><summary><b class="${r.status}">${r.status}</b><strong>${escape(r.title)}</strong>
    <span>${escape(r.state)} · ${r.width} · ${r.theme}</span></summary>
    <p>${escape(r.section)} · <a href="${escape(to)}">#${escape(hash)}</a> / ${escape(r.route)} · ${severity(r)}</p>
    <p>${escape(expected)}</p><pre>${escape(details)}</pre><div class="images">${images(r)}</div>
    <pre>${escape(r.target ?? "")}\n${escape(step)}</pre></details>`;
}

export function report(
  options: Options,
  rows: Result[],
  issues: string[],
  delta: ReturnType<typeof differences>,
  metadata: {revision: string},
) {
  const {output, manifest, mode, selected} = options;
  const save = (file: string, value: string) => writeFileSync(join(output, file), value);
  const counts = Object.fromEntries(states.map((state) => [state, rows.filter((r) => r.status === state).length]));
  const unique = new Set(selected.filter((c) => !c.audit).map((c) => c.route)).size;
  const repeated = selected.filter((c) => c.audit).length;
  const coverage =
    mode === "inventory"
      ? 0
      : selected.reduce((n, c) => n + (c.kind === "receipt" && mode !== "workspace" ? 2 : 1), 0) *
        options.widths.length *
        options.themes.length;
  const required = coverage + 1 + new Set(selected.map((c) => c.home)).size;
  if (new Set(rows.map((r) => r.key)).size !== required || rows.length !== required)
    issues.push(`Expected ${required} distinct observations, collected ${rows.length}`);
  for (const r of rows) {
    if (navigation(r) || r.status !== "PASS") continue;
    if (!r.reference || ((mode === "fixtures" || mode === "workspace") && !r.actual)) issues.push("Missing evidence " + r.key);
  }
  const exit = issues.length || counts.FAIL ? 1 : counts.MANUAL || counts.BLOCKED || counts.UNMAPPED ? 2 : 0;
  const summary = {
    mode,
    unique,
    repeated,
    counts,
    issues,
    required,
    exit,
    changes: options.baseline
      ? Object.fromEntries(
          [...new Set(delta.map((d) => d.change))].map((change) => [change, delta.filter((d) => d.change === change).length]),
        )
      : undefined,
  };
  save("summary.json", JSON.stringify(summary, null, 2) + "\n");
  save("manifest.json", JSON.stringify(manifest, null, 2) + "\n");
  const columns = [
    "fleet",
    "home",
    "section",
    "route",
    "title",
    "state",
    "width",
    "theme",
    "status",
    "reason",
    "severity",
    "id",
    "target",
    "reference",
    "actual",
    "diff",
    "previousDiff",
  ];
  save(
    "cases.csv",
    [
      columns,
      ...rows.map((r) => [
        r.fleet,
        r.home,
        r.section,
        r.route,
        r.title,
        r.state,
        r.width,
        r.theme,
        r.status,
        r.reason,
        severity(r),
        r.id ?? "",
        r.target ?? "",
        r.reference?.image ?? "",
        r.actual?.image ?? "",
        r.diff ?? "",
        r.previousDiff ?? "",
      ]),
    ]
      .map((row) => row.map(csv).join(","))
      .join("\r\n") + "\r\n",
  );
  const groups = manifest.fleets.map(({name, home}) => {
    const group = rows.filter((r) => r.home === home);
    return group.length
      ? `<section><h2>${escape(name)} <span>#${escape(home)}</span></h2>${group.map((r) => entry(options, r)).join("")}</section>`
      : "";
  });
  save(
    "index.html",
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>Fleet Prism · ${mode}</title><style>
body{margin:4vw auto;width:min(94%,1100px);background:#11131a;color:#f6f5fc;font:16px/1.5 system-ui}
a,b,h1{color:#c2b6ff}h1{margin:0}span,pre{color:#bbbcd2;font-weight:400;font-size:14px}pre{white-space:pre-wrap;overflow-wrap:anywhere}
summary{display:flex;align-items:center;gap:12px;flex-wrap:wrap;padding:12px 0;cursor:pointer}summary:hover{text-decoration:underline}
summary span{margin-left:auto}details{border-top:1px solid #393a49}b{font-size:12px;display:inline-block;min-width:88px}.PASS{color:#93dabf}.FAIL{color:#ffb6bb}.MANUAL,.BLOCKED,.UNMAPPED{color:#f3cb87}
.images{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(240px,100%),1fr));gap:8px}img{display:block;max-width:100%;margin-top:6px}
input,select{font:inherit;padding:7px;color:inherit;background:#222432;border:1px solid #545569;border-radius:6px;max-width:95%}
</style><h1>Fleet Prism</h1><p>${mode} · ${unique} primary · ${repeated} audit placements · ${escape(metadata.revision.slice(0, 10))}</p>
<p>${states.map((s) => `<b class="${s}">${counts[s]} ${s}</b>`).join(" ")} · <a href="cases.csv">CSV</a> · <a href="results.json">Observations</a> · <a href="comparison.json">Baseline</a> · <a href="run.json">Run details</a></p>
<p>Counts include navigation. Pixel comparisons use zero tolerance and no masks. Static receipts only verify rendering. External actions need independent evidence.</p>
<pre class="FAIL">${escape(issues.join("\n"))}</pre>
<input id="query" type="search" aria-label="Find a fleet or case" placeholder="Find a fleet or case"> <select id="filter" aria-label="Filter observations"><option value="">All observations</option>${states.map((s) => `<option>${s}</option>`).join("")}</select>
${groups.join("")}
<script>
const query=document.querySelector("#query"),filter=document.querySelector("#filter");
function search(){for(const section of document.querySelectorAll("section")){
  for(const row of section.querySelectorAll("details")){
    row.hidden=!!(filter.value&&filter.value!==row.dataset.status)||!(section.querySelector("h2").textContent+" "+row.textContent).toLowerCase().includes(query.value.toLowerCase());
  }
  section.hidden=!section.querySelector("details:not([hidden])");
}}
query.oninput=filter.onchange=search;
</script></html>`,
  );
  console.log(JSON.stringify(summary), join(output, "index.html"));
  return exit;
}
