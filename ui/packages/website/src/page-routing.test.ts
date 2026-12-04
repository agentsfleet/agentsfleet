import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { IncomingMessage, ServerResponse } from "node:http";
import { Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Connect } from "vite";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { websiteRouting } from "../scripts/page-routing";

let root: string;

beforeAll(() => {
  root = mkdtempSync(join(tmpdir(), "agentsfleet-page-routing-"));
  mkdirSync(join(root, "dist"));
  writeFileSync(join(root, "404.html"), "<h1>Source recovery</h1>");
  writeFileSync(join(root, "dist", "404.html"), "<h1>Built recovery</h1>");
  writeFileSync(join(root, "dist", "index.html"), "<h1>Home</h1>");
});

afterAll(() => rmSync(root, { recursive: true, force: true }));

function install(hook: "configureServer" | "configurePreviewServer", directory = root) {
  const handlers: Connect.NextHandleFunction[] = [];
  const server = {
    middlewares: { use: (handler: Connect.NextHandleFunction) => handlers.push(handler) },
    config: { root: directory, build: { outDir: "dist" } },
    transformIndexHtml: vi.fn(async (_url: string, html: string) => html + "<!--dev-->"),
  };
  const afterViteAssets = websiteRouting()[hook](server);
  afterViteAssets();
  return { before: handlers[0], after: handlers[1], transform: server.transformIndexHtml };
}

async function request(handler: Connect.NextHandleFunction, method: string, url?: string) {
  const message = new IncomingMessage(new Socket());
  message.method = method;
  message.url = url;
  const response = new ServerResponse(message);
  const head = vi.spyOn(response, "writeHead");
  const end = vi.spyOn(response, "end");
  const next = vi.fn();
  await handler(message, response, next);
  return { url: message.url, head, end, next };
}

it.each([["GET", "/examples"], ["HEAD", "/examples/?from=bookmark"]])(
  "permanently redirects %s requests for %s before serving files", async (method, path) => {
    const { before } = install("configurePreviewServer");
    const { head, end, next } = await request(before, method, path);
    expect(head).toHaveBeenCalledWith(308, { Location: "/#works-with" });
    expect(end).toHaveBeenCalledWith();
    expect(next).not.toHaveBeenCalled();
  },
);

it.each<[string, string | undefined, string | undefined]>([
  ["GET", "/agents?client=bot", "/agents/index.html"],
  ["GET", "/privacy/", "/privacy/index.html"],
  ["HEAD", "/terms", "/terms/index.html"],
  ["GET", "/assets/icon.svg", "/assets/icon.svg"],
  ["GET", undefined, undefined],
])("passes %s %s to Vite as %s", async (method, path, expected) => {
  const { before } = install("configureServer");
  const result = await request(before, method, path);
  expect(result.url).toBe(expected);
  expect(result.next).toHaveBeenCalledWith();
  expect(result.head).not.toHaveBeenCalled();
});

it("opens the gallery in development and leaves its URL for the preview fallback", async () => {
  const gallery = "/_design-system/";
  expect((await request(install("configureServer").before, "GET", gallery)).url).toBe("/app.html");
  expect((await request(install("configurePreviewServer").before, "GET", gallery)).url).toBe(gallery);
});

it("transforms the source recovery page for a direct request during development", async () => {
  const { before, transform } = install("configureServer");
  const { head, end, next } = await request(before, "GET", "/404.html");
  expect(transform).toHaveBeenCalledWith("/404.html", "<h1>Source recovery</h1>");
  expect(head).toHaveBeenCalledWith(404, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-cache" });
  expect(end).toHaveBeenCalledWith("<h1>Source recovery</h1><!--dev-->");
  expect(next).not.toHaveBeenCalled();
});

it.each(["/nested/missing", "/missing.html", "/404.html", undefined])(
  "serves the compiled recovery page when %s reaches the preview fallback", async (path) => {
    const { after, transform } = install("configurePreviewServer");
    const { head, end, next } = await request(after, "GET", path);
    expect(head).toHaveBeenCalledWith(404, expect.objectContaining({ "Content-Type": "text/html; charset=utf-8" }));
    expect(end).toHaveBeenCalledWith("<h1>Built recovery</h1>");
    expect(next).not.toHaveBeenCalled();
    expect(transform).not.toHaveBeenCalled();
  },
);

it("returns the recovery status and headers with an empty HEAD response", async () => {
  const { after } = install("configurePreviewServer");
  const { head, end } = await request(after, "HEAD", "/nested/missing");
  expect(head).toHaveBeenCalledWith(404, expect.objectContaining({ "Content-Type": "text/html; charset=utf-8" }));
  expect(end).toHaveBeenCalledWith(undefined);
});

it("leaves existing HTML entries and unsupported methods to Vite", async () => {
  const { before, after } = install("configurePreviewServer");
  for (const result of [
    await request(after, "GET", "/index.html?lang=en"),
    await request(before, "POST", "/examples"),
    await request(after, "POST", "/missing"),
  ]) {
    expect(result.next).toHaveBeenCalledWith();
    expect(result.head).not.toHaveBeenCalled();
  }
});

it("forwards a missing recovery file to Vite's error handler", async () => {
  const unbuilt = join(root, "unbuilt");
  const { after } = install("configurePreviewServer", unbuilt);
  const { next, head } = await request(after, "GET", "/missing");
  expect(next).toHaveBeenCalledWith(expect.objectContaining({ code: "ENOENT", path: join(unbuilt, "dist", "404.html") }));
  expect(head).not.toHaveBeenCalled();
});
