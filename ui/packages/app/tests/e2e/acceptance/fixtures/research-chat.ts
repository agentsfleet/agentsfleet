import type { Page } from "@playwright/test";

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { expect } from "@playwright/test";
import { z } from "zod";
import { SUMMARY_PREVIEW_MAX_ROWS } from "@/components/domain/shared/summary/SummaryPreview";
import { Accepted } from "./chat-walk";
import { refreshSessionToken } from "./clerk-admin";
import { cliEnv, deleteCliKey, makeCliStateDir, mintCliKey, spawnAgentsfleet, writeCliState } from "./cli-runner";
import { JWT_CACHE_PATH } from "./constants";
import { runtimeModelRef } from "./fleet-create";
import { uniqueTag } from "./observation";
import { PRIME_PERSON } from "./prime-walk";
import { matchesFetchedPageUrl } from "./research-url";

export interface ResearchToolCall {
  readonly name: string;
  readonly status: string;
  readonly arguments: Record<string, unknown>;
  readonly sources?: unknown;
}

export const ROOT = fileURLToPath(new URL("../../../../../../../", import.meta.url));
export const FIXTURE_FILES_DIR = path.join(ROOT, "tests/fixtures/fleets/files");
export const ANSWER_TIMEOUT_MS = 180_000;
export const RENDER_TIMEOUT_MS = 15_000;

const cacheSchema = z.record(z.string(), z.object({ sessionJwt: z.string(), sessionId: z.string() }));
const ToolSources = z.array(z.object({ url: z.url({ protocol: /^https?$/ }), title: z.string().nullish() })).min(1);
const Reservation = z.object({ run_id: z.uuidv7(), vendor: z.string(), operation: z.string(), call_count: z.number().int() });

export async function createFromCommandLine(workspaceId: string, name: string, message: string) {
  const api = process.env.NEXT_PUBLIC_API_URL;
  if (!api) throw new Error("NEXT_PUBLIC_API_URL is required");
  const jwt = cacheSchema.parse(JSON.parse(readFileSync(JWT_CACHE_PATH, "utf8")))[PRIME_PERSON]?.sessionJwt;
  if (!jwt) throw new Error("signed-in person session is missing from fixture cache");
  const key = await mintCliKey(api, jwt, `prime-research-cli-${uniqueTag()}`);
  const { root, stateDir } = await makeCliStateDir("prime-research-cli-");
  try {
    await writeCliState(stateDir, workspaceId, key.key, api, "prime-workspace");
    const model = await runtimeModelRef({ sessionJwt: key.key }, workspaceId);
    const env = cliEnv({ AGENTSFLEET_STATE_DIR: stateDir, AGENTSFLEET_API_URL: api, AGENTSFLEET_API_KEY: key.key });
    const result = await spawnAgentsfleet(["--json", "fleet", "create", message, "--name", name, "--model", model], env, ANSWER_TIMEOUT_MS);
    return { result, model };
  } finally {
    await deleteCliKey(api, jwt, key.id);
    await rm(root, { recursive: true, force: true });
  }
}

export function verifyResearchWebCalls(
  calls: ReadonlyArray<ResearchToolCall>,
  localStub: boolean,
): { readonly top: string; readonly fetchedUrl: string; readonly expectedSources: ReadonlyMap<string, string> } {
  const web = calls.filter((call) => call.name === "web_search" || call.name === "web_fetch");
  if (localStub) {
    expect(web.map((call) => [call.name, call.status])).toEqual([["web_search", "succeeded"], ["web_fetch", "succeeded"]]);
  } else {
    expect([web[0]?.name, web[0]?.status]).toEqual(["web_search", "succeeded"]);
    expect(web.slice(1).every((call) => call.name === "web_fetch")).toBe(true);
  }
  const searchSources = ToolSources.parse(web[0]?.sources);
  const top = searchSources[0]?.url;
  if (!top) throw new Error("search returned no first source");
  const fetches = web.slice(1);
  for (const call of fetches) {
    const rawUrl = call.arguments["url"];
    expect(matchesFetchedPageUrl(top, rawUrl), `expected web_fetch url ${String(rawUrl)} to match ${top}`).toBe(true);
  }
  const succeededFetches = fetches.filter((call) => call.status === "succeeded");
  expect(succeededFetches).toHaveLength(1);
  const succeededFetch = succeededFetches[0];
  const rawFetchedUrl = succeededFetch?.arguments["url"];
  if (typeof rawFetchedUrl !== "string") throw new Error("succeeded web_fetch missing url argument");
  const fetchedUrl = new URL(rawFetchedUrl).href;
  const fetchSources = ToolSources.parse(succeededFetch?.sources);
  const expectedSources = new Map<string, string>();
  for (const { url, title } of [...searchSources, ...fetchSources]) {
    expectedSources.set(url, title?.trim() || expectedSources.get(url) || url);
  }
  return { top, fetchedUrl, expectedSources };
}

export function webReservations(workspace: string, fleet: string, turn: string) {
  const command = `
    set -eu
    source scripts/local-dev.sh
    dev_state
    dev_compose exec -T postgres psql --no-psqlrc -qAt -U agentsfleet -d "$DEV_DB" -v ON_ERROR_STOP=1 -v workspace="$1" -v fleet="$2" -v turn="$3"
  `;
  const input = `
    SELECT row_to_json(reservation) FROM (
      SELECT r.id AS run_id, w.vendor, w.operation, w.call_count
        FROM loops.runs r
        JOIN loops.run_web_calls w ON w.run_id = r.id
       WHERE r.workspace_id = :'workspace'::uuid AND r.fleet_id = :'fleet'::uuid AND r.turn_id = :'turn'::uuid
       ORDER BY r.id, w.operation, w.vendor
    ) reservation;
  `;
  const rows = execFileSync("bash", ["-c", command, "web-reservations", workspace, fleet, turn], {
    cwd: ROOT, input, encoding: "utf8", stdio: ["pipe", "pipe", "inherit"], timeout: RENDER_TIMEOUT_MS,
  }).trim();
  return rows ? rows.split("\n").map((row) => Reservation.parse(JSON.parse(row))) : [];
}

export async function expectAnswerAndSources(
  page: Page,
  question: string,
  firstPage: readonly string[],
  expected: ReadonlyMap<string, string>,
) {
  const chat = page.getByRole("log", { name: "Chat" });
  await expect(chat.locator('[data-role="user"]').filter({ hasText: question })).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  const answer = chat.locator('[data-role="assistant"]').last();
  await expect(answer.locator("p").filter({ hasText: /reserv|document|illustrat|designat|set aside/i }).first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  const expectedHrefs = new Set(firstPage.map((href) => new URL(href).href));
  expect(expectedHrefs.size).toBeGreaterThan(0);
  await expect
    .poll(async () => {
      const hrefs = await answer.getByRole("link").evaluateAll((elements) =>
        elements
          .filter((el) => {
            const rect = el.getBoundingClientRect();
            return rect.width > 0 && rect.height > 0;
          })
          .map((el) => el.getAttribute("href"))
          .filter((href): href is string => typeof href === "string" && href.length > 0),
      );
      for (const href of hrefs) {
        try {
          if (expectedHrefs.has(new URL(href, page.url()).href)) return href;
        } catch {
          // Ignore malformed hrefs while checking remaining links in the answer.
        }
      }
      return null;
    }, { timeout: RENDER_TIMEOUT_MS })
    .not.toBeNull();
  const sources = page.getByRole("region", { name: "Sources", exact: true });
  const filesAndLinks = sources.locator("details", { has: page.locator("summary", { hasText: "Files and links" }) });
  await expect(filesAndLinks).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  if ((await filesAndLinks.getAttribute("open")) === null) {
    await filesAndLinks.locator(":scope > summary").click();
  }
  if (expected.size > SUMMARY_PREVIEW_MAX_ROWS) {
    const preview = sources.getByRole("region", { name: "Web sources", exact: true });
    await expect(preview.getByRole("listitem")).toHaveCount(SUMMARY_PREVIEW_MAX_ROWS, { timeout: RENDER_TIMEOUT_MS });
    await sources.getByRole("button", { name: `View all ${expected.size} sources`, exact: true }).click();
  }
  await expect(sources.getByRole("link")).toHaveCount(expected.size, { timeout: RENDER_TIMEOUT_MS });
  for (const [url, label] of expected) {
    const link = sources.locator(`a[href=${JSON.stringify(url)}]`);
    await expect(link).toHaveText(label, { timeout: RENDER_TIMEOUT_MS });
  }
}

export async function renderLargePhoto(page: Page, answer: string): Promise<Buffer> {
  const dataUrl = await page.evaluate((label) => {
    const w = 6000, h = 4000, canvas = document.createElement("canvas");
    canvas.width = w; canvas.height = h;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2d canvas unavailable");
    const img = ctx.createImageData(w, h);
    let seed = 0x517cc1b7;
    for (let i = 0; i < img.data.length; i += 4) {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      img.data[i] = seed & 255; img.data[i + 1] = (seed >>> 8) & 255; img.data[i + 2] = (seed >>> 16) & 255; img.data[i + 3] = 255;
    }
    ctx.putImageData(img, 0, 0);
    ctx.fillStyle = "#ffffff"; ctx.fillRect(1400, 1450, 3200, 1100);
    ctx.fillStyle = "#000000"; ctx.font = "bold 640px monospace"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
    ctx.fillText(label, w / 2, h / 2);
    return canvas.toDataURL("image/jpeg", 0.65);
  }, answer);
  return Buffer.from(dataUrl.slice(dataUrl.indexOf(",") + 1), "base64");
}

export async function postMultipartTurn(workspaceId: string, fleetId: string, form: FormData) {
  const api = process.env.NEXT_PUBLIC_API_URL;
  if (!api) throw new Error("NEXT_PUBLIC_API_URL is required");
  const entryCache = cacheSchema.parse(JSON.parse(readFileSync(JWT_CACHE_PATH, "utf8")))[PRIME_PERSON];
  if (!entryCache) throw new Error("signed-in person session is missing from fixture cache");
  const url = `${api}/v1/workspaces/${workspaceId}/fleets/${fleetId}/messages`;
  const send = (jwt: string) => fetch(url, { method: "POST", headers: { Authorization: `Bearer ${jwt}` }, body: form, signal: AbortSignal.timeout(ANSWER_TIMEOUT_MS) });
  let res = await send(entryCache.sessionJwt);
  if (res.status === 401) { await res.body?.cancel(); res = await send(await refreshSessionToken(entryCache.sessionId)); }
  expect(res.status, `multipart file send failed: ${await res.clone().text()}`).toBe(202);
  return Accepted.parse(await res.json());
}
