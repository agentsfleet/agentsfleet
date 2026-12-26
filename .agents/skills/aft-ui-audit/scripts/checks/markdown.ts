import type {Locator, Page} from "@playwright/test";
import {equal, ok} from "node:assert/strict";
import {FLEET_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {capture} from "../evidence";
import {load} from "../reference";
import {check, type Surface} from "./harness";

const TURN_AT = "2026-12-08T11:44:00.000Z";
const TURN_ID = "0199a801-1000-7000-8000-0000000000e1";
const REQUEST = "Verify Markdown and progress";
const LITERAL = '{"command":"pnpm test -- title","literal":true}';
const SAMPLE = [
  "**Summary:** Verification completed with _italic emphasis_ and `inline_code`.",
  "",
  "1. **Ordered item**",
  "   - Nested bullet with `title.trim()`",
  "   - Preserves punctuation like `What's new?`",
  "2. **Checklist**",
  "   - [x] Verified streaming render",
  "   - [ ] Pending live approval",
  "",
  "> Blockquote callout for operator review.",
  "",
  "| Check | Status |",
  "| --- | --- |",
  "| Markdown | Ready |",
  "",
  "```json",
  LITERAL,
  "```",
].join("\n");
const SETTLED = {
  ...SCHEDULE_TURN,
  turn_id: TURN_ID,
  fleet_id: FLEET_ID,
  workspace_id: WORKSPACE,
  created_at: TURN_AT,
  updated_at: TURN_AT,
  event_type: "chat",
  actor: "steer:fixture-owner",
  request_json: JSON.stringify({message: REQUEST}),
  response_text: SAMPLE,
  tool_calls: null,
  status: "processed",
};

/** Markdown while it streams, once settled and after a reload, and the progress that comes before it. */
export function markdownAndProgress(surface: Surface, probe: string) {
  const {options, theme} = surface;
  return check(surface, {
    home: "chat-outcomes",
    id: "markdown-and-progress",
    title: "FleetMarkdown rendering (streaming, settled, reload) and progress sequence (Queued -> Working -> Thinking -> tool)",
    expected: "Queued -> Working (no Thinking without reasoning) -> Thinking on reasoning chunk -> concrete tool -> streaming/settled/reloaded Markdown (nested lists, bold, italic, code, table, blockquote, checklist, literal JSON).",
  }, async (app, r) => {
    await app.clock.setFixedTime(new Date(TURN_AT));
    let settled = false;
    await app.route("**/fleets/*/messages?*", (route) =>
      route.fulfill({json: {items: settled ? [SETTLED] : [], next_cursor: null, total: null}}));
    await app.route(`**/fleets/*/turns/${TURN_ID}`, (route) =>
      route.fulfill({json: settled ? SETTLED : {...SETTLED, status: "received", response_text: null}}));
    await load(app, probe + "?restoreChat=1", theme);
    const reply = app.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
    await stream(app, probe, reply, () => {settled = true;});
    await expectMarkdown(reply, "settled");
    r.actual = await capture(reply, options.output, r.key, "target");
    await app.reload({waitUntil: "domcontentloaded"});
    await app.evaluate(async (name) => {
      document.documentElement.dataset.theme = name;
      await document.fonts.ready;
    }, theme);
    await expectMarkdown(reply, "reloaded");
    return "Queued -> Working (no spurious Thinking) -> Thinking (on reasoning) -> tool -> streaming, settled, and reloaded Markdown all verified";
  });
}

async function stream(app: Page, probe: string, reply: Locator, settle: () => void) {
  const transport = probe + "/fixture/conversation/frames";
  await app.waitForFunction(async (url) => (await (await fetch(url)).json()).readers > 0, transport);
  const send = async (kind: string, data: object) => {
    const res = await app.request.post(transport, {data: {kind, turn_id: TURN_ID, fencing_token: "1", ...data}});
    ok(res.ok(), `Failed posting SSE frame ${kind}`);
  };
  const answer = (text: string, seq: number) => send("chunk", {text_kind: "answer", text, stream_contiguous: true, stream_seq: seq});
  const start = {actor: SETTLED.actor, event_type: "chat", message: REQUEST, created_at: TURN_AT};
  await send("turn_admitted", start);
  await reply.getByRole("status", {name: "Queued"}).waitFor();
  await send("turn_received", start);
  await reply.getByText("Working", {exact: true}).waitFor();
  const thinking = reply.getByRole("button", {name: "Thinking", exact: true});
  equal(await thinking.count(), 0, "Thinking appeared without a reasoning event");
  await send("chunk", {
    text_kind: "reasoning",
    text: "Inspecting markdown formatting and literal output.",
    stream_start: true,
    stream_contiguous: true,
    stream_seq: 0,
  });
  await thinking.waitFor();
  await send("tool_call_started", {name: "web_search", call_id: "md-1", args_redacted: {query: "IANA example domains"}});
  await reply.getByText("IANA example domains", {exact: true}).waitFor();
  await send("tool_call_completed", {name: "web_search", call_id: "md-1", status: "succeeded", ms: 220});
  const middle = SAMPLE.indexOf("> Blockquote");
  await answer(SAMPLE.slice(0, middle), 1);
  await reply.locator("strong", {hasText: "Summary:"}).waitFor();
  await reply.locator("ol li ul li").first().waitFor();
  await answer(SAMPLE.slice(middle), 2);
  settle();
  await send("turn_complete", {...SETTLED, final_reply: SAMPLE, pending_approvals: 0, fleet_status: "active"});
}

async function expectMarkdown(reply: Locator, stage: string) {
  const literal = reply.locator("pre code").first();
  await literal.waitFor();
  ok((await literal.innerText()).includes(LITERAL), `${stage}: fenced JSON not literal`);
  for (const [subject, selector, hasText, least] of [
    ["bold label", "strong", "Summary:", 1],
    ["italics", "em", "italic emphasis", 1],
    ["inline code", "code.fleet-inline-code", "inline_code", 1],
    ["nested list", "ol li ul li", undefined, 2],
    ["blockquote", "blockquote", undefined, 1],
    ["markdown table", "table th", undefined, 2],
    ["checklist ticks", 'input[type="checkbox"]', undefined, 2],
  ] as const) {
    ok((await reply.locator(selector, {hasText}).count()) >= least, `${stage}: missing ${subject}`);
  }
}
