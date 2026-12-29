import { readFile } from "node:fs/promises";
import { expect, type Locator } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, WORKSPACE } from "../helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";

function structure(reply: Locator) {
  return reply.evaluate(root => Array.from(root.querySelectorAll("h1,h2,h3,h4,h5,h6,p,li,pre,th,td,sup,del")).map(node =>
    [node.tagName, node.textContent, getComputedStyle(node).textAlign]));
}

test("streamed Markdown settles and reopens with the same structure and no automatic image requests", async ({page, chatProbe}, info) => {
  const turn = "0199a801-1000-7000-8000-0000000000d7";
  const pageErrors: string[] = [];
  page.on("pageerror", err => pageErrors.push(err.message));
  const reads = {streams: 0, history: 0, detail: 0};
  page.on("request", request => {
    const path = new URL(request.url()).pathname;
    if (request.method() !== "GET" || !path.includes("/fleets/")) return;
    if (path.endsWith("/turns/stream")) reads.streams++;
    else if (path.endsWith("/messages")) reads.history++;
    else if (path.endsWith("/turns/" + turn)) reads.detail++;
  });
  const answer = await readFile(new URL("../../../../../rustd/guffbolt/tests/fixtures/markdown-torture-test.md", import.meta.url), "utf8");
  const start = {actor: "steer:fixture-owner", event_type: "chat", message: "Review the release.", created_at: "2026-12-08T11:44:00.000Z"};
  const row = {...SCHEDULE_TURN, ...start, turn_id: turn, fleet_id: FLEET_ID, workspace_id: WORKSPACE, updated_at: start.created_at,
    request_json: JSON.stringify({message: start.message}), response_text: answer, tool_calls: null, status: "processed"};
  let complete = false;
  let images = 0;
  await page.route("https://example.invalid/**", route => { images++; return route.abort(); });
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: complete ? [row] : [], next_cursor: null, total: null}}));
  await page.route("**/fleets/*/turns/" + turn, route => route.fulfill({json: complete ? row : {...row, status: "received", response_text: null}}));
  await page.goto(chatProbe + "?restoreChat=1");
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  await expect.poll(() => reads.history).toBeGreaterThan(0);
  const openingReads = {...reads};
  const send = async (kind: string, data: object) => {
    const response = await page.request.post(transport, {data: {kind, turn_id: turn, fencing_token: "1", ...data}});
    expect(response.ok()).toBe(true);
  };
  await send("turn_received", start);
  const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"] .fleet-markdown').last();
  const cuts = [0, 1, 7, answer.indexOf("Ready") + 3, answer.indexOf("| Left") + 2, answer.indexOf("const greet") + 5,
    answer.indexOf("[reference]") + 3, answer.length];
  for (const [i, end] of cuts.slice(1).entries()) {
    await send("chunk", {text_kind: "answer", text: answer.slice(cuts[i], end), stream_start: i === 0, stream_contiguous: true, stream_seq: i});
    if (i === 2) {
      await expect(reply.locator("h1")).toHaveText("Release notes");
      await expect(reply.locator("strong")).toHaveText("Rea");
    }
  }
  await expect(reply.locator("table")).toHaveCount(2);
  await expect(reply.locator("pre").last()).toContainText("viewport");
  await expect(reply.locator("strong").first()).toHaveText("Ready");
  await expect(reply.locator("th").first()).toHaveCSS("padding", "4px 8px");
  await expect(reply.locator("td").first()).toHaveCSS("padding", "4px 8px");
  const heading = await reply.locator("h1").first().elementHandle();
  const live = await structure(reply);
  const composer = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  await composer.fill("Follow up while the reply is running");
  await expect(composer).toBeFocused();
  expect(await structure(reply)).toEqual(live);
  expect(reads).toEqual(openingReads);
  complete = true;
  await send("turn_complete", {...row, final_reply: answer, pending_approvals: 0, fleet_status: "active"});
  await expect(page.getByRole("button", {name: "Show less", exact: true})).toBeVisible();
  expect(await structure(reply)).toEqual(live);
  expect(await heading.evaluate(node => node.isConnected)).toBe(true);
  await expect(composer).toHaveValue("Follow up while the reply is running");
  expect(reads.streams).toBe(1);
  // The saved detail supplies artifacts for this reply's workspace references.
  await expect.poll(() => reads.detail).toBe(openingReads.detail + 1);
  expect(reads.history).toBe(openingReads.history);
  await info.attach("fleet-chat-requests", {body: JSON.stringify(reads), contentType: "application/json"});
  await page.reload();
  await page.getByRole("button", {name: "Show more", exact: true}).click();
  await expect(reply.locator("table")).toHaveCount(2);
  expect(await structure(reply)).toEqual(live);
  await expect(reply.locator("th").nth(1)).toHaveCSS("text-align", "center");
  await expect(reply.locator("th").nth(2)).toHaveCSS("text-align", "right");
  expect(await reply.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  const code = reply.locator("pre").last();
  // Chromium drops a link's jump while another scroll is still moving.
  const scrolled = await code.evaluateHandle(el => ({
    end: new Promise<number>(resolve => el.addEventListener("scrollend", () => resolve(el.scrollLeft), {once: true})),
  }));
  await code.press("ArrowRight");
  expect(await scrolled.evaluate(({end}) => end)).toBeGreaterThan(0);
  await reply.locator("sup a").first().press("Enter");
  await expect(reply.locator(".footnotes li")).toBeInViewport();
  expect(images).toBe(0);
  await expect(reply.locator("input[type=checkbox]")).toHaveCount(4);
  await expect(reply.locator("li li input").first()).toBeDisabled();
  await expect(reply.locator("a[href^='mailto:']")).toHaveText("test@example.org");
  await expect(reply.locator("script,iframe,details,a[href^='javascript:'],a[href^='data:']")).toHaveCount(0);
  await expect(reply.locator("pre").filter({hasText: "graph LR"})).toHaveCount(1);
  const wide = reply.getByRole("region", {name: "Table", exact: true}).last();
  await wide.press("ArrowRight");
  await expect.poll(() => wide.evaluate(el => el.scrollWidth <= el.clientWidth || el.scrollLeft > 0)).toBe(true);
  expect(pageErrors).toEqual([]);
  await reply.locator("h1").first().scrollIntoViewIfNeeded();
  await info.attach("markdown", {body: await page.screenshot({scale:"css", animations:"disabled"}), contentType:"image/png"});
  for (const [theme, body, heading, divider] of [
    ["dark", "rgb(215, 225, 237)", "rgb(245, 246, 248)", "rgb(42, 64, 87)"],
    ["light", "rgb(32, 36, 43)", "rgb(32, 36, 43)", "rgb(183, 203, 215)"],
  ] as const) {
    await page.evaluate(value => document.documentElement.setAttribute("data-theme", value), theme);
    await expect(reply.locator("p").first()).toHaveCSS("color", body);
    await expect(reply.locator("h1").first()).toHaveCSS("color", heading);
    await expect(reply.locator("td").first()).toHaveCSS("color", body);
    await expect(reply.locator("td").first()).toHaveCSS("border-top-color", divider);
  }
});

test("a live task report renders inline and fenced code from the saved request", async ({page, chatProbe}) => {
  const task = "0199a801-1000-7000-8000-000000000008";
  const turn = "0199a801-1000-7000-8000-0000000000e1";
  const actor = `durable_task_report:${task}`;
  const at = "2026-12-08T11:44:00.000Z";
  const markdown = ["The **title check** passed after waiting with `sleep 60`.", "", "```sh", "pnpm test -- title-regression", "```"].join("\n");
  const detail = {...SCHEDULE_TURN, turn_id: turn, fleet_id: FLEET_ID, actor, event_type: "chat",
    created_at: at, updated_at: at, response_text: "", request_json: JSON.stringify({
      kind: "durable_task_report", durable_task_id: task, title: "Verify the release", state: "done", summary: markdown,
    })};
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: [], next_cursor: null}}));
  await page.route(`**/fleets/*/turns/${turn}`, route => route.fulfill({json: detail}));
  await page.goto(chatProbe + "?restoreChat=1");
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  expect((await page.request.post(transport, {data: {kind: "turn_complete", turn_id: turn, actor, event_type: "chat",
    created_at: at, status: "processed", final_reply: "", fencing_token: "1", pending_approvals: 0, fleet_status: "active"}})).ok()).toBe(true);
  const report = page.getByRole("log", {name: "Chat"}).locator('[data-role="system"]').filter({hasText: "Task report"});
  await expect(report.getByText("Verify the release · Done", {exact: true})).toBeVisible();
  await expect(report.locator("strong")).toHaveText("title check");
  const inline = report.locator(".fleet-inline-code");
  await expect(inline).toHaveText("sleep 60");
  await expect(report.locator("pre code")).toHaveText("pnpm test -- title-regression");
  await expect(report.getByRole("button", {name: "Copy code"})).toBeVisible();
  for (const [theme, ink, fill] of [
    ["dark", "rgb(245, 246, 248)", "rgb(32, 55, 80)"],
    ["light", "rgb(32, 36, 43)", "rgb(228, 240, 244)"],
  ] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(inline).toHaveCSS("color", ink);
    await expect(report.locator("[data-code-block]")).toHaveCSS("background-color", fill);
  }
});

test("tight, loose, nested and mixed GitHub tasks keep markers and text aligned", async ({page, chatProbe, isMobile}) => {
  await page.goto(chatProbe + "?alignment=1&tasks=1");
  const body = page.getByRole("log").locator(".fleet-markdown");
  await expect(body.locator("input[type=checkbox]:disabled")).toHaveCount(5);
  await expect(body.locator("input:checked")).toHaveCount(3);
  await expect(body.locator("ul > li:not(.task-list-item)").last()).toHaveCSS("list-style-type", "disc");
  await expect(body.locator("li ul > li:not(.task-list-item)")).toHaveCSS("list-style-type", "circle");
  await expect(body.locator("ol > li:not(.task-list-item)")).toHaveCSS("list-style-type", "decimal");
  for (const width of isMobile ? [390, 320] : [1440]) {
    await page.setViewportSize({width, height: isMobile ? 844 : 900});
    for (const theme of ["light", "dark"]) {
      await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      const metrics = await body.evaluate(async el => {
        await document.fonts.ready;
        const left = el.getBoundingClientRect().left;
        return Array.from(el.querySelectorAll("input"), input => {
          const box = input.getBoundingClientRect();
          const range = document.createRange();
          const text = [...input.parentNode!.childNodes].find(node => node.nodeType === Node.TEXT_NODE && node.textContent?.trim());
          if (!text) throw new Error("Missing task label");
          range.selectNodeContents(text);
          const lines = [...range.getClientRects()].filter(rect => rect.width > 0);
          const first = lines[0]!;
          return {offset: box.left - left, gap: first.left - box.right,
            aligned: lines.every(line => Math.abs(line.left - first.left) < 1),
            center: Math.abs(box.top + box.height / 2 - first.top - first.height / 2)};
        });
      });
      expect(metrics[1]!.offset).toBeGreaterThan(metrics[0]!.offset + 12);
      for (const box of metrics) {
        expect(box.offset).toBeGreaterThanOrEqual(-1);
        expect(box.gap).toBeGreaterThan(1);
        expect(box.aligned).toBe(true);
        expect(box.center).toBeLessThan(4);
      }
    }
  }
});
