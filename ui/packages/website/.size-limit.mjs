import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";

// Vite can split shared code into different chunks as the other routes change.
// Count each script, module preload and stylesheet linked by the homepage once.
const html = readFileSync(new URL("./dist/index.html", import.meta.url), "utf8");
const { document } = new JSDOM(html, { url: "https://agentsfleet.net/" }).window;

function landingAssets(selector, suffix) {
  const paths = new Set();
  for (const element of document.querySelectorAll(selector)) {
    const url = new URL(element.src || element.href);
    if (url.origin === document.location.origin && url.pathname.startsWith("/assets/") && url.pathname.endsWith(suffix)) {
      paths.add(`dist${url.pathname}`);
    }
  }
  if (!paths.size) throw new Error(`No ${suffix} assets found in dist/index.html`);
  return [...paths];
}

// Fixed budgets leave about 16–18% above the 103.08 kB JS and 16.90 kB CSS baseline.
export default [
  {
    name: "landing (critical path)",
    path: landingAssets('script[src], link[rel~="modulepreload"][href]', ".js"),
    limit: "120 kB",
    gzip: true,
  },
  {
    name: "landing css",
    path: landingAssets('link[rel~="stylesheet"][href]', ".css"),
    limit: "20 kB",
    gzip: true,
  },
];
