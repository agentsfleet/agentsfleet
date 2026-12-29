#!/usr/bin/env bun
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { mkdirSync, readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { JSDOM } from "jsdom";
import { loadEnv } from "vite";
import Home from "../src/pages/Home";
import Fleets from "../src/pages/Fleets";
import NotFound from "../src/pages/NotFound";
import Privacy from "../src/pages/Privacy";
import Terms from "../src/pages/Terms";
import { GuideFooter } from "../src/components/SiteFooter";
import { SiteLayout } from "../src/components/SiteLayout";
import { buildLlmsText } from "../src/lib/llms-text";
import { DEFAULT_WAITLIST_URL, DOCS_URL, MARKETING_SITE_URL } from "../src/lib/site-links";

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const publicRoot = resolve(packageRoot, "public");
const root = MARKETING_SITE_URL + "/";
const env = loadEnv(process.argv[2] || "production", packageRoot, "VITE_");
const waitlistUrl = env.VITE_WAITLIST_URL?.trim() || DEFAULT_WAITLIST_URL;
const homepage = new JSDOM(renderToStaticMarkup(createElement(Home, { waitlistUrl }))).window.document;
const template = readFileSync(resolve(packageRoot, "agents/index.html"), "utf8");
const article = renderToStaticMarkup(createElement(Fleets, { signup: waitlistUrl }));
const guide = new JSDOM(template.replace("<!--connection-guide-->", () => article)
  .replace("<!--guide-footer-->", () => renderToStaticMarkup(createElement(GuideFooter)))).window.document;
const productText = "# agentsfleet\n\n" + buildLlmsText(homepage, root).replace(/^# /, "> ") +
  `- [Answer mentions in Slack](${DOCS_URL}/fleets/slack)\n` +
  `- [Plain-text documentation index](${DOCS_URL}/llms.txt)\n`;
const guideText = buildLlmsText(guide, root);

mkdirSync(publicRoot, { recursive: true });
await Bun.write(resolve(publicRoot, "openapi.json"), Bun.file(resolve(packageRoot, "../../../public/openapi.json")));
await Bun.write(resolve(publicRoot, "llms.txt"), productText +
  `- [llms-full.txt](${root}llms-full.txt)\n`);
await Bun.write(resolve(publicRoot, "llms-full.txt"), productText + "\n" + guideText);

const appTemplate = readFileSync(resolve(packageRoot, "app.html"), "utf8");
for (const [slug, Page] of [["privacy", Privacy], ["terms", Terms], ["404", NotFound]]) {
  const dom = new JSDOM(appTemplate);
  const doc = dom.window.document;
  doc.querySelector("noscript").remove();
  doc.getElementById("root").innerHTML = renderToStaticMarkup(
    createElement(SiteLayout, { waitlistUrl }, createElement(Page)),
  );
  const title = doc.querySelector("main h1").textContent;
  doc.title = `${title} | agentsfleet`;
  const description = doc.querySelector('meta[name="description"]');
  if (Page === NotFound) {
    description.content = doc.querySelector("main h1 + p").textContent;
    const robots = doc.createElement("meta");
    robots.name = "robots";
    robots.content = "noindex";
    doc.head.appendChild(robots);
    await Bun.write(resolve(packageRoot, "404.html"), dom.serialize());
  } else {
    description.content = `Read the ${title} for agentsfleet.`;
    const canonical = doc.createElement("link");
    canonical.rel = "canonical";
    canonical.href = new URL(slug, root).href;
    doc.head.appendChild(canonical);
    const directory = resolve(packageRoot, slug);
    mkdirSync(directory, { recursive: true });
    await Bun.write(resolve(directory, "index.html"), dom.serialize());
  }
}
