import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { gunzipSync } from "node:zlib";
import { z } from "zod";
import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

const capture = z.looseObject({event: z.string(), properties: z.record(z.string(), z.unknown())});
const ingest = z.object({batch: z.array(capture)});
const PROJECT = "phc_orbit_test";

async function buildScript(host: string, key: string, enabled: string) {
  const {stdout} = await promisify(execFile)("bun", ["scripts/build-orbit.mjs"], {
    env: {...process.env, AGENTSFLEET_UI_ENV_FILE: "", NEXT_PUBLIC_POSTHOG_KEY: key,
      NEXT_PUBLIC_POSTHOG_ENABLED: enabled, NEXT_PUBLIC_POSTHOG_HOST: host},
    timeout: 20_000,
  });
  return stdout;
}

test("Orbit ships no analytics when disabled or missing a key", async () => {
  expect(await buildScript("", PROJECT, "false")).toBe("");
  expect(await buildScript("", "", "true")).toBe("");
});

test("Orbit counts visits and whole games with an anonymous browser ID", async ({page, chatProbe}) => {
  const script = await buildScript(chatProbe + "/posthog", PROJECT, "true");
  const download = Promise.withResolvers<void>();
  await page.route("**/orbit-analytics.js", async route => {
    await download.promise;
    await route.fulfill({contentType: "text/javascript", body: script});
  });
  // Simulate a human visitor only in this local fixture. The real SDK filters automated browsers.
  await page.addInitScript(project => {
    Object.defineProperties(navigator, {
      webdriver: {value: false}, userAgentData: {value: undefined}, userAgent: {value: "Mozilla/5.0"},
    });
    localStorage.setItem("ph_" + project + "_posthog", JSON.stringify({
      distinct_id: "dashboard-user", $groups: {workspace: "dashboard-workspace"},
    }));
  }, PROJECT);
  const events: Array<z.infer<typeof capture>> = [];
  const unexpected: string[] = [];
  await page.route(chatProbe + "/posthog/**", async route => {
    if (new URL(route.request().url()).pathname !== "/posthog/e/") {
      unexpected.push(route.request().url());
      await route.abort();
      return;
    }
    const body = route.request().postDataBuffer();
    if (!body) throw new Error("Missing PostHog event");
    const payload = body[0] === 0x1f ? gunzipSync(body) : body;
    const json = payload.toString();
    expect(json).not.toMatch(/dashboard-user|dashboard-workspace|private|"(?:\$set|\$set_once|\$unset)"/);
    events.push(...ingest.parse(JSON.parse(json)).batch);
    await route.fulfill({json: {status: 1}});
  });
  await page.clock.install();
  try {
    await page.goto(chatProbe + "/orbit.html?utm_source=private#account-menu", {waitUntil: "domcontentloaded"});
    for (let life = 0; life < 3; life++) {
      await page.keyboard.press("Space");
      await page.clock.runFor(2500);
    }
    await expect(page.getByRole("status")).toHaveText("Game over · Restart to play");
    expect(events).toHaveLength(0);
  } finally {
    download.resolve();
  }
  await expect(page).toHaveURL(chatProbe + "/orbit.html");
  await expect.poll(() => events.map(e => e.event)).toEqual(["orbit_opened", "orbit_started", "orbit_completed"]);
  const visitor = events[0]?.properties.distinct_id;
  expect(visitor).toEqual(expect.any(String));
  expect(visitor).not.toBe("dashboard-user");
  for (const {event, properties} of events) {
    const base = {source: "account_menu", distinct_id: visitor, token: PROJECT,
      $insert_id: expect.any(String), $process_person_profile: false};
    expect(properties).toEqual(event === "orbit_completed" ? {
      ...base, score: Number(await page.locator("[data-points]").textContent()), duration_ms: expect.any(Number),
    } : base);
  }
  expect(events[2]?.properties.duration_ms).toBeGreaterThan(5000);
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain("private");

  await page.keyboard.press("r");
  await page.keyboard.press("Space");
  await page.keyboard.press("q");
  await page.getByRole("button", {name: "Play again"}).click();
  await expect.poll(() => events.slice(3).map(e => e.event)).toEqual(["orbit_started"]);
  await page.reload();
  await expect.poll(() => events.slice(4)).toEqual([
    expect.objectContaining({event: "orbit_opened", properties: expect.objectContaining({source: "direct", distinct_id: visitor})}),
  ]);
  expect(unexpected).toEqual([]);
});
