import { createReadStream } from "node:fs";
import { execFile } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { promisify } from "node:util";
import { test as base } from "@playwright/test";
import { applicationCss } from "./fleet-output-browser-assets";
import { summary, detail } from "@/tests/helpers/task-reads";
import { FLEET_DETAIL, FLEET_ID, MODEL, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";
import { visualDurableTaskDetail, visualDurableTaskPage } from "./refresh-visual-data";
import { visualWakeup } from "./refresh-wakeup-data";
import { RESEARCH, researchTurn } from "./web-research-data";
import { NEW_FLEET, newFleetTurn } from "./new-fleet-data";

const LIVE = `/live/v1/workspaces/${WORKSPACE}`;
const FLEET_LIST = `${LIVE}/fleets`;
// `GET F/<list>`: the lists beside a fleet's chat. Empty unless a scenario names rows.
const FLEET_CHILD = new RegExp(`^${LIVE}/fleets/([^/]+)/(schedules|triggers|integration-grants|memories|messages|turns/stream)$`);
const HEARTBEAT = 'event: heartbeat\ndata: {"kind":"heartbeat"}\n\n';

export const test = base.extend<object, {chatProbe: string}>({
  chatProbe: [async ({browserName}, provideProbe) => {
    const appRoot = path.resolve(import.meta.dirname, "../../..");
    const built = await promisify(execFile)("bun", ["tests/e2e/fixtures/chat-browser-build.ts"],
      {cwd: appRoot, maxBuffer: 4_000_000, timeout: 20_000});
    const css = await applicationCss(appRoot);
    // The New fleet scenario's fleets, by id, with the first message that made each. A page load starts with none.
    const created = new Map<string, Awaited<ReturnType<typeof readSend>> & {name: string}>();
    const gameAssets = new Map([
      ["/orbit.html", "text/html"], ["/orbit.js", "text/javascript"], ["/orbit-court.js", "text/javascript"], ["/orbit.css", "text/css"],
    ]);
    async function handleRequest(request: http.IncomingMessage, response: http.ServerResponse) {
      const url = new URL(request.url ?? "/", "http://localhost");
      if (url.pathname.startsWith("/v1/")) url.pathname = `/live${url.pathname}`;
      const source = new URL(request.headers.referer ?? "http://localhost");
      const json = (body: unknown, status = 200) => {response.writeHead(status, {"content-type": "application/json"}); response.end(JSON.stringify(body));};
      const child = FLEET_CHILD.exec(url.pathname);
      const gameAsset = gameAssets.get(url.pathname);
      if (url.pathname === "/orbit-analytics.js") {
        // Never use deployment analytics in the fixture. The analytics tests supply a local build.
        response.writeHead(200, {"content-type": "text/javascript"});
        response.end();
      } else if (gameAsset) {
        response.writeHead(200, {"content-type": gameAsset + "; charset=utf-8"});
        createReadStream(path.join(appRoot, "public", url.pathname)).pipe(response);
      } else if (url.pathname === "/guffy.webp" || url.pathname === "/guffy-flight.webp") {
        response.writeHead(200, {"content-type": "image/webp"});
        createReadStream(path.join(appRoot, "public", url.pathname)).pipe(response);
      } else if (url.pathname === FLEET_LIST && request.method === "POST") {
        // A first message makes the scenario's fleet; a repeat of one operation answers the same fleet.
        const {message, uploads} = await readSend(request);
        const replayed = created.has(NEW_FLEET.id);
        created.set(NEW_FLEET.id, {name: NEW_FLEET.name, message, uploads});
        json({fleet: {...FLEET_DETAIL, id: NEW_FLEET.id, name: NEW_FLEET.name}, accepted: {turn_id: NEW_FLEET.turnId, disposition: "started"}, replayed}, replayed ? 200 : 201);
      } else if (child?.[2] === "messages" && request.method === "POST") {
        await readSend(request);
        json({turn_id: NEW_FLEET.turnId, status: "accepted", disposition: "started", replayed: false}, 202);
      } else if (url.pathname === FLEET_LIST && request.method === "GET" && source.searchParams.has("research")) {
        json({items: [{...FLEET_DETAIL, id: FLEET_ID, name: RESEARCH.name, status: "active"}], total: null, next_cursor: null});
      } else if (url.pathname === FLEET_LIST && request.method === "GET" && source.searchParams.has("newFleet")) {
        json({items: [...created].map(([id, fleet]) => ({...FLEET_DETAIL, id, name: fleet.name})), total: null, next_cursor: null});
      } else if (url.pathname === FLEET_LIST && request.method === "GET" && source.searchParams.has("visual")) {
        const scenario = source.searchParams.get("state");
        const name = scenario === "wake-up" ? "Merge watch" : scenario === "activity" ? "Launch review" : scenario === "error" ? "Deploy monitor" : "Release watch";
        json({items: [{...FLEET_DETAIL, name, status: "active"}], total: null, next_cursor: null});
      } else if (url.pathname === FLEET_LIST && request.method === "GET" && source.searchParams.has("alignment")) {
        const extra = source.searchParams.has("scale") ? Array.from({length: 11}, (_, index) => ({
          ...FLEET_DETAIL, id: `0199a801-1000-7000-8000-${String(index + 10).padStart(12, "0")}`, name: `review-fleet-${index + 2}`,
        })) : [];
        json({items: [{...FLEET_DETAIL, name: "ci-repairer"}, ...extra], total: null, next_cursor: null});
      } else if (url.pathname === `${LIVE}/models` && request.method === "GET") {
        json({items: [{...MODEL, is_default: true}], next_cursor: null});
      } else if (child?.[2] === "turns/stream") {
        response.writeHead(200, {"content-type": "text/event-stream", "cache-control": "no-cache"});
        response.write(HEARTBEAT);
      } else if (child?.[2] === "messages" && source.searchParams.has("research")) {
        json({items: [researchTurn(SCHEDULE_TURN, source.searchParams.has("plain"))], total: null, next_cursor: null});
      } else if (child?.[2] === "messages") {
        // The new fleet's thread: its first message, answered.
        const made = created.get(child[1] ?? "");
        json({items: made ? [{...newFleetTurn(SCHEDULE_TURN, made.message), uploads: made.uploads}] : [], total: null, next_cursor: null});
      } else if (child?.[2] === "schedules") {
        json({schedules: source.searchParams.get("state") === "wake-up" ? [visualWakeup(Date.now())] : []});
      } else if (child?.[2] === "memories") {
        json({items: [], total: 0, next_cursor: null});
      } else if (child) {
        json({items: []});
      } else if (request.url === "/probe.js") {
        response.writeHead(200, {"content-type": "text/javascript"}); response.end(built.stdout);
      } else if (request.url?.includes("/durable_tasks")) {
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
      } else if (request.url?.startsWith("/turn-details?")) {
        const query = url.searchParams;
        const owned = query.get("workspace") === SCHEDULE_TURN.workspace_id && query.get("fleet") === SCHEDULE_TURN.fleet_id;
        json({...SCHEDULE_TURN, turn_id: query.get("turn"), response_text: "Native recorded support review."}, owned ? 200 : 404);
      } else {
        if (request.headers["sec-fetch-dest"] === "document") created.clear();
        response.writeHead(200, {"content-type": "text/html"});
        response.end(`<html data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><style>${css}</style></head><body><div id="root"></div><script type="module" src="/probe.js"></script></body></html>`);
      }
    }
    const server = http.createServer((request, response) => {
      void handleRequest(request, response).catch(error => {
        response.writeHead(500);
        response.end(String(error));
      });
    });
    await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    if (!address || typeof address === "string") throw new Error(`${browserName} chat fixture did not bind a TCP port`);
    try {await provideProbe(`http://127.0.0.1:${address.port}`);}
    finally {server.closeAllConnections(); await new Promise<void>(resolve => server.close(() => resolve()));}
  }, {scope: "worker"}],
});

async function readSend(request: http.IncomingMessage) {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(Buffer.from(chunk));
  const body = Buffer.concat(chunks);
  const type = request.headers["content-type"] ?? "";
  if (!type.startsWith("multipart/form-data")) return {message: String(JSON.parse(body.toString()).message), uploads: []};
  const form = await new Response(body, {headers: {"content-type": type}}).formData();
  const first = form.get("request");
  if (!(first instanceof Blob)) throw new Error("Missing request part");
  const {message} = JSON.parse(await first.text()) as {message: string};
  const uploads = form.getAll("file").map((file, index) => {
    if (typeof file === "string") throw new Error("Missing file bytes");
    return {id: String(index), name: file.name, media_type: file.type, size_bytes: file.size};
  });
  return {message, uploads};
}
