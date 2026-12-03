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
import { buildLlmsText } from "../src/lib/llms-text";
import { DEFAULT_WAITLIST_URL, DOCS_URL, MARKETING_SITE_URL } from "../src/lib/site-links";

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const publicRoot = resolve(packageRoot, "public");
const root = MARKETING_SITE_URL + "/";
const env = loadEnv(process.argv[2] || "production", packageRoot, "VITE_");
const waitlistUrl = env.VITE_WAITLIST_URL?.trim() || DEFAULT_WAITLIST_URL;
const homepage = new JSDOM(renderToStaticMarkup(createElement(Home, { waitlistUrl }))).window.document;
const template = readFileSync(resolve(packageRoot, "agents/index.html"), "utf8");
const article = renderToStaticMarkup(createElement(Fleets));
const guide = new JSDOM(template.replace("<!--connection-guide-->", () => article)).window.document;
const productText = "# agentsfleet\n\n" + buildLlmsText(homepage, root).replace(/^# /, "> ") +
  `- [Answer mentions in Slack](${DOCS_URL}/fleets/slack)\n` +
  `- [Plain-text documentation index](${DOCS_URL}/llms.txt)\n`;
const guideText = buildLlmsText(guide, root);

mkdirSync(publicRoot, { recursive: true });
await Bun.write(resolve(publicRoot, "openapi.json"), Bun.file(resolve(packageRoot, "../../../public/openapi.json")));
await Bun.write(resolve(publicRoot, "llms.txt"), productText +
  `- [Full plain-text guide](${root}llms-full.txt)\n`);
await Bun.write(resolve(publicRoot, "llms-full.txt"), productText + "\n" + guideText);
