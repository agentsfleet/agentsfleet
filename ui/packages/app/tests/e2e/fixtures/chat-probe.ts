import { createReadStream } from "node:fs";
import { readFile } from "node:fs/promises";
import { execFile } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { promisify } from "node:util";
import { test as base } from "@playwright/test";
import { applicationCss } from "./fleet-output-browser-assets";
import { summary, detail } from "@/tests/helpers/task-reads";
import { FLEET_DETAIL, FLEET_ID, MODEL, WORKSPACE, pageOf } from "@/tests/helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";
import { visualDurableTaskDetail, visualDurableTaskPage } from "./refresh-visual-data";
import { visualWakeup } from "./refresh-wakeup-data";
import { RESEARCH, researchTurn } from "./web-research-data";
import { NEW_FLEET, newFleetTurn } from "./new-fleet-data";

const LIVE = `/live/v1/workspaces/${WORKSPACE}`;
const FLEET_LIST = `${LIVE}/fleets`;
const artifactId = "0199a801-1000-7000-8000-0000000000f3";
const report = "Domain,Reserved\nexample.com,true\n";
const imageId = "0199a801-1000-7000-8000-0000000000f4";
const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aC1sAAAAASUVORK5CYII=", "base64");
const extras = Array.from({length: 10}, (_, i) => ({
  id: `0199a801-1000-7000-8000-10000000000${i}`, reference: `/workspace/output-${i}.csv`,
  available: true, size_bytes: report.length, sha256: "0".repeat(64),
}));
const generated = {
  response_text: `${extras.map(file => `[Output](${file.reference})`).join(" ")} [Report](/workspace/domains.csv) ![Capture](/workspace/screenshot.png) [Private](/workspace/private.txt)`,
  artifacts: [...extras, {id: imageId, reference: "/workspace/screenshot.png", available: true, size_bytes: png.length, sha256: "0".repeat(64)},
    {id: artifactId, reference: "/workspace/domains.csv", available: true, size_bytes: report.length, sha256: "0".repeat(64)}],
};
// `GET F/<list>`: the lists beside a fleet's chat. Empty unless a scenario names rows.
const FLEET_CHILD = new RegExp(`^${LIVE}/fleets/([^/]+)/(schedules|triggers|access|repositories|memories|messages|turns/stream)$`);
const HEARTBEAT = 'event: heartbeat\ndata: {"kind":"heartbeat"}\n\n';

type CreatedFleet = Awaited<ReturnType<typeof readSend>> & {name: string};
type ProbeCtx = {appRoot: string; built: string; css: string; created: Map<string, CreatedFleet>; readers: Set<http.ServerResponse>};
type JsonReply = (body: unknown, status?: number) => void;

const GAME_ASSETS = new Map([
  ["/orbit.html", "text/html"], ["/orbit.js", "text/javascript"], ["/orbit-court.js", "text/javascript"], ["/orbit.css", "text/css"],
]);

export const test = base.extend<object, {chatProbe: string}>({
  chatProbe: [async ({browserName}, provideProbe) => {
    const appRoot = path.resolve(import.meta.dirname, "../../..");
    const prebuilt = process.env.AF_DRY_CHAT_PROBE_FILE;
    const built = prebuilt
      ? await readFile(prebuilt, "utf8")
      : (await promisify(execFile)("bun", ["tests/e2e/fixtures/chat-browser-build.ts"],
          {cwd: appRoot, maxBuffer: 4_000_000, timeout: 20_000})).stdout;
    const ctx: ProbeCtx = {appRoot, built, css: await applicationCss(appRoot), created: new Map(), readers: new Set()};
    const server = http.createServer((request, response) => {
      void handleRequest(ctx, request, response).catch(error => {
        response.writeHead(500);
        response.end(String(error));
      });
    });
    await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    if (!address || typeof address === "string") throw new Error(`${browserName} chat fixture did not bind a TCP port`);
    try {await provideProbe(`http://127.0.0.1:${address.port}`);}
    finally {for (const reader of ctx.readers) reader.end(); server.closeAllConnections(); await new Promise<void>(resolve => server.close(() => resolve()));}
  }, {scope: "worker"}],
});

async function handleRequest(ctx: ProbeCtx, request: http.IncomingMessage, response: http.ServerResponse) {
  const url = new URL(request.url ?? "/", "http://localhost");
  if (url.pathname.startsWith("/v1/")) url.pathname = `/live${url.pathname}`;
  const source = new URL(request.headers.referer ?? "http://localhost");
  const json: JsonReply = (body, status = 200) => {
    response.writeHead(status, {"content-type": "application/json"});
    response.end(JSON.stringify(body));
  };
  // Drive the real EventSource/fetch transport, reducer, assistant-ui runtime and routed UI.
  if (url.pathname === "/fixture/conversation/frames") {
    if (request.method === "DELETE") for (const reader of ctx.readers) reader.end();
    if (request.method === "POST") {
      const body: Buffer[] = [];
      for await (const chunk of request) body.push(Buffer.from(chunk));
      const frame = JSON.parse(Buffer.concat(body).toString());
      for (const reader of ctx.readers) reader.write(`event: ${frame.kind}\ndata: ${JSON.stringify(frame)}\n\n`);
    }
    json({readers: ctx.readers.size});
    return;
  }
  if (url.pathname.endsWith("/turns/stream") && source.searchParams.has("restoreChat")) {
    response.writeHead(200, {"content-type": "text/event-stream", "cache-control": "no-cache"});
    response.write(HEARTBEAT);
    ctx.readers.add(response);
    response.once("close", () => ctx.readers.delete(response));
    return;
  }
  if (serveAsset(ctx, url.pathname, response)) return;
  if (await serveApi(ctx, request, url, source, response, json)) return;
  if (request.headers["sec-fetch-dest"] === "document") ctx.created.clear();
  response.writeHead(200, {"content-type": "text/html"});
  response.end(`<html data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><style>${ctx.css}</style></head><body><div id="root"></div><script type="module" src="/probe.js"></script></body></html>`);
}

function serveAsset(ctx: ProbeCtx, pathname: string, response: http.ServerResponse): boolean {
  const gameAsset = GAME_ASSETS.get(pathname);
  if (pathname === "/orbit-analytics.js") {
    // Never use deployment analytics in the fixture. The analytics tests supply a local build.
    response.writeHead(200, {"content-type": "text/javascript"});
    response.end();
    return true;
  }
  if (gameAsset) {
    response.writeHead(200, {"content-type": `${gameAsset}; charset=utf-8`});
    createReadStream(path.join(ctx.appRoot, "public", pathname)).pipe(response);
    return true;
  }
  if (["/guffy.webp", "/guffy-setup.webp", "/guffy-flight.webp"].includes(pathname)) {
    response.writeHead(200, {"content-type": "image/webp"});
    createReadStream(path.join(ctx.appRoot, "public", pathname)).pipe(response);
    return true;
  }
  if (pathname === "/probe.js") {
    response.writeHead(200, {"content-type": "text/javascript"});
    response.end(ctx.built);
    return true;
  }
  return false;
}

async function serveApi(
  ctx: ProbeCtx, request: http.IncomingMessage, url: URL, source: URL, response: http.ServerResponse, json: JsonReply,
): Promise<boolean> {
  if (url.pathname === "/live/v1/tenants/me/apps/github/repositories" && request.method === "GET") {
    json({connected: true, items: [{full_name: "agentsfleet/linkwarden", private: false, default_branch: "main"}], next_cursor: null});
    return true;
  }
  const child = FLEET_CHILD.exec(url.pathname);
  if (url.pathname === FLEET_LIST && request.method === "POST") {
    const sent = await readSend(request);
    const replayed = ctx.created.has(NEW_FLEET.id);
    ctx.created.set(NEW_FLEET.id, {name: NEW_FLEET.name, ...sent});
    json({fleet: {...FLEET_DETAIL, id: NEW_FLEET.id, name: NEW_FLEET.name}, accepted: {turn_id: NEW_FLEET.turnId, disposition: "started"}, replayed}, replayed ? 200 : 201);
    return true;
  }
  const sent = ctx.created.get(NEW_FLEET.id);
  if (request.method === "GET" && sent?.message === "Prepare the domains report." &&
      url.pathname === `${FLEET_LIST}/${NEW_FLEET.id}/turns/${NEW_FLEET.turnId}/artifacts/${imageId}/download`) {
    response.writeHead(200, {"Content-Type": "application/octet-stream", "Content-Disposition": 'attachment; filename="screenshot.png"',
      "Cache-Control": "private, no-store", "X-Content-Type-Options": "nosniff"});
    response.end(png);
    return true;
  }
  if (request.method === "GET" && sent?.message === "Prepare the domains report." &&
      url.pathname === `${FLEET_LIST}/${NEW_FLEET.id}/turns/${NEW_FLEET.turnId}/artifacts/${artifactId}/download`) {
    response.writeHead(200, {"Content-Type": "application/octet-stream", "Content-Disposition": 'attachment; filename="domains.csv"'});
    response.end(report);
    return true;
  }
  const saved = sent?.files.find(({id}) => url.pathname ===
    `${FLEET_LIST}/${NEW_FLEET.id}/turns/${NEW_FLEET.turnId}/uploads/${id}/download`);
  if (request.method === "GET" && saved) {
    response.writeHead(200, {"Content-Type": "application/octet-stream",
      "Content-Disposition": `attachment; filename*=UTF-8''${encodeURIComponent(saved.file.name)}`});
    response.end(Buffer.from(await saved.file.arrayBuffer()));
    return true;
  }
  if (url.pathname === FLEET_LIST && request.method === "GET") {
    return serveFleetList(ctx.created, source, json);
  }
  if (url.pathname === `${LIVE}/models` && request.method === "GET") {
    json({items: [{...MODEL, is_default: true}], next_cursor: null});
    return true;
  }
  if (child) return serveFleetChild(ctx.created, request, child, source, response, json);
  if (request.url?.includes("/durable_tasks")) {
    serveDurableTasks(url, source, response, json);
    return true;
  }
  if (request.url?.startsWith("/turn-details?")) {
    const query = url.searchParams;
    const owned = query.get("workspace") === SCHEDULE_TURN.workspace_id && query.get("fleet") === SCHEDULE_TURN.fleet_id;
    json({...SCHEDULE_TURN, turn_id: query.get("turn"), response_text: "Native recorded support review."}, owned ? 200 : 404);
    return true;
  }
  return false;
}

function serveFleetList(created: Map<string, CreatedFleet>, source: URL, json: JsonReply): boolean {
  if (source.searchParams.has("restoreChat")) {
    json({items: [{...FLEET_DETAIL, name: "Restore and verify", status: "active"}], total: null, next_cursor: null});
    return true;
  }
  if (source.searchParams.has("research")) {
    json({items: [{...FLEET_DETAIL, id: FLEET_ID, name: RESEARCH.name, status: "active"}], total: null, next_cursor: null});
    return true;
  }
  if (source.searchParams.has("newFleet")) {
    json({items: [...created].map(([id, fleet]) => ({...FLEET_DETAIL, id, name: fleet.name})), total: null, next_cursor: null});
    return true;
  }
  if (source.searchParams.has("visual")) {
    const scenario = source.searchParams.get("state");
    const name = scenario === "wake-up" ? "Merge watch" : scenario === "activity" ? "Launch review" : scenario === "error" ? "Deploy monitor" : "Release watch";
    json({items: [{...FLEET_DETAIL, name, status: "active"}], total: null, next_cursor: null});
    return true;
  }
  if (source.searchParams.has("alignment")) {
    const extra = source.searchParams.has("scale") ? Array.from({length: 11}, (_, index) => ({
      ...FLEET_DETAIL, id: `0199a801-1000-7000-8000-${String(index + 10).padStart(12, "0")}`, name: `review-fleet-${index + 2}`,
    })) : [];
    json({items: [{...FLEET_DETAIL, name: "ci-repairer"}, ...extra], total: null, next_cursor: null});
    return true;
  }
  return false;
}

async function serveFleetChild(
  created: Map<string, CreatedFleet>, request: http.IncomingMessage, child: RegExpExecArray, source: URL,
  response: http.ServerResponse, json: JsonReply,
): Promise<boolean> {
  if (child[2] === "messages" && request.method === "POST") {
    await readSend(request);
    json({turn_id: NEW_FLEET.turnId, status: "accepted", disposition: "started", replayed: false}, 202);
  } else if (child[2] === "turns/stream") {
    response.writeHead(200, {"content-type": "text/event-stream", "cache-control": "no-cache"});
    response.write(HEARTBEAT);
    if (source.searchParams.has("historyGap")) response.write('event: catching_up\ndata: {"kind":"catching_up","dropped":1}\n\n');
  } else if (child[2] === "messages" && source.searchParams.has("research")) {
    json({items: [researchTurn(SCHEDULE_TURN, source.searchParams.has("plain"))], total: null, next_cursor: null});
  } else if (child[2] === "messages") {
    const made = created.get(child[1] ?? "");
    json({items: made ? [{...newFleetTurn(SCHEDULE_TURN, made.message), uploads: made.uploads, ...(made.message === "Prepare the domains report." ? generated : {})}] : [], total: null, next_cursor: null});
  } else if (child[2] === "schedules") {
    json(pageOf(source.searchParams.get("state") === "wake-up" ? [visualWakeup(Date.now())] : []));
  } else if (child[2] === "memories") {
    json({items: [], total: 0, next_cursor: null});
  } else {
    json({items: []});
  }
  return true;
}

function serveDurableTasks(url: URL, source: URL, response: http.ServerResponse, json: JsonReply) {
  const isList = url.pathname.endsWith("/durable_tasks");
  if (source.searchParams.has("visual")) {
    const selected = source.searchParams.get("state");
    const scenario = selected === "activity" || selected === "wake-up" || selected === "empty" || selected === "completed" || selected === "error" ? selected : "running";
    const started = Date.now();
    json(isList ? visualDurableTaskPage(scenario, started) : visualDurableTaskDetail(scenario, started));
    return;
  }
  if (source.searchParams.has("newFleet") || source.searchParams.has("research")) {json({items: [], next_cursor: null}); return;}
  const task = {...summary(undefined, "running"), title: "Validate the Linkwarden repair"};
  if (!isList) response.setHeader("etag", `"${"a".repeat(64)}"`);
  json(isList ? {items: [task], next_cursor: null} : detail(task));
}

async function readSend(request: http.IncomingMessage) {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(Buffer.from(chunk));
  const body = Buffer.concat(chunks);
  const type = request.headers["content-type"] ?? "";
  if (!type.startsWith("multipart/form-data")) return {message: String(JSON.parse(body.toString()).message), uploads: [], files: []};
  const form = await new Response(body, {headers: {"content-type": type}}).formData();
  const first = form.get("request");
  if (!(first instanceof Blob)) throw new Error("Missing request part");
  const {message} = JSON.parse(await first.text()) as {message: string};
  const files = form.getAll("file").map((file, index) => {
    if (typeof file === "string") throw new Error("Missing file bytes");
    return {id: `0199a801-1000-7000-8000-${String(index).padStart(12, "0")}`, file};
  });
  const uploads = files.map(({id, file}) => ({id, name: file.name, media_type: file.type, size_bytes: file.size}));
  return {message, uploads, files};
}
