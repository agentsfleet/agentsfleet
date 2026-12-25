import {checkFiles} from "./files";
import type {Browser, Page} from "@playwright/test";
import type {Options, Result} from "./model";
import {equal, ok} from "node:assert/strict";
import {FLEET_DETAIL, FLEET_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {savedToolTrace} from "@fixtures/fleet-tool-cases";
import {capture} from "./evidence";
import {COLORS, coreResult, FIXED_TIME, message, recordError} from "./model";
import {checkNeutralInk, DOCUMENT, load, mount} from "./reference";

const TURN_AT = "2026-12-08T11:44:00.000Z";
const STREAM_TURN_ID = "0199a801-1000-7000-8000-0000000000e1";

const MARKDOWN_SAMPLE = [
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
  '{"command":"pnpm test -- title","literal":true}',
  "```",
].join("\n");

export async function runCoreChecks(
  browser: Browser,
  options: Options,
  emit: (r: Result) => void,
  probe?: string,
) {
  const dir = options.output;
  await checkFiles(browser, options, emit);
  const ctxOpts = {
    timezoneId: "UTC",
    locale: "en-US",
    deviceScaleFactor: 1,
    serviceWorkers: "block" as const,
    reducedMotion: options.motion ? ("no-preference" as const) : ("reduce" as const),
  };

  for (const theme of options.themes) {
    // 1. Walkthrough interactive "search web" + Enter + Replay search + receipt + citation
    {
      const r = coreResult(
        "tool-audit",
        "Tool walkthrough",
        "walkthrough-search-web",
        "Search web walkthrough, replay, receipt inspection, and citation",
        theme,
        1440,
        probe ? "react-render" : "reference",
        "Typing 'search web' + Enter jumps to web_search; Replay search steps through Sending… -> Queued -> Working -> Thinking -> Searching the web; receipt expands with input/result and external citation.",
      );
      const page = await browser.newPage({...ctxOpts, viewport: {width: 1440, height: 900}});
      try {
        await page.clock.install({time: new Date(FIXED_TIME)});
        await mount(page, options.reference);
        await load(page, DOCUMENT + "#tool-audit", theme);
        const search = page.getByRole("searchbox", {name: "Find a tool in this chat"});
        await search.fill("search web");
        await search.press("Enter");
        const turn = page.locator("#audit-tool-web_search");
        await turn.waitFor({state: "visible"});
        const replayBtn = turn.getByRole("button", {name: "Replay search", exact: true});
        await replayBtn.click();
        const progress = turn.locator("#search-progress");
        const seen: string[] = [];
        for (const [label, stepMs] of [
          ["Sending…", 1100],
          ["Queued", 1200],
          ["Working", 1000],
          ["Thinking · 1s", 1100],
          ["Searching the web · IANA example domains", 1850],
        ] as const) {
          await page.waitForFunction(
            (expected) => document.querySelector("#search-progress")?.textContent?.includes(expected),
            label,
          );
          seen.push(label);
          await page.clock.runFor(stepMs);
        }
        equal(await progress.isHidden(), true, "Replay progress must hide after result settles");
        const receipt = turn.locator('details[data-tool="web_search"]');
        if (!(await receipt.evaluate((el) => (el as HTMLDetailsElement).open))) {
          await receipt.locator(":scope > summary").press("Enter");
        }
        const detailText = await receipt.innerText();
        ok(detailText.includes("IANA example domains"), "Expanded web_search receipt missing query argument");
        ok(detailText.includes("2 sources") || detailText.includes("example.com"), "Expanded web_search receipt missing result");
        const citation = turn.locator("a.reply-citation");
        equal(await citation.getAttribute("href"), "https://www.iana.org/help/example-domains");
        equal(await citation.getAttribute("target"), "_blank");
        r.reference = await capture(turn, dir, r.key, "reference");
        let reactNote = "";
        if (probe) {
          const app = await browser.newPage({...ctxOpts, viewport: {width: 1440, height: 900}});
          try {
            await load(app, probe + "?research=1", theme);
            const chat = app.getByRole("log", {name: "Chat"});
            const group = chat.getByRole("button", {name: /^Tool activity:/}).first();
            if (await group.count()) await group.press("Enter");
            const appReceipt = chat.locator('li[data-tool="web_search"]').first();
            await appReceipt.waitFor();
            const toggle = appReceipt.getByRole("button", {expanded: false}).first();
            if (await toggle.count()) await toggle.press("Enter");
            ok((await appReceipt.innerText()).includes("IANA"), "React web_search receipt missing query/results");
            const appCite = chat.getByRole("link", {name: /IANA|Example Domains/i}).first();
            await appCite.waitFor();
            r.actual = await capture(chat.locator('[data-role="assistant"]').first(), dir, r.key, "target");
            reactNote = " + React web_search receipt & citation verified";
          } finally {
            await app.close();
          }
        }
        r.observed = `Sequence [${seen.join(" -> ")}], receipt input/output + citation verified${reactNote}`;
      } catch (err) {
        r.observed = message(err);
        recordError(r, message(err));
      } finally {
        await page.close();
      }
      emit(r);
    }

    // 2. Three-tier error model + expired question focus/draft preservation + retry demotion
    {
      const r = coreResult(
        "chat-outcomes",
        "Chat outcomes",
        "three-tier-error-model",
        "Three-tier error model (recovered, amber attention, expired focus/draft, red failure & retry demotion)",
        theme,
        1440,
        probe ? "react-render" : "reference",
        "Tier 1 recovered calls neutral/green header + amber details (zero red); Tier 2 attention/approval/question/cancel/policy/expired in amber with focus+draft preservation; Tier 3 red only on latest unresolved failure, muted row after confirmed retry (not repeated text).",
      );
      const colors = COLORS[theme];
      const page = await browser.newPage({...ctxOpts, viewport: {width: 1440, height: 900}});
      try {
        await mount(page, options.reference);
        await load(page, DOCUMENT + "#chat-outcomes", theme);

        // Tier 1: recovered across two tool groups -> green checkmark summary, amber detail inside, zero red
        const recoveredTurn = page.locator("#chat-outcomes");
        const groups = recoveredTurn.locator("details.tool-example-group");
        equal(await groups.count(), 2, "Expected 2 tool groups in #chat-outcomes");
        for (let i = 0; i < 2; i++) {
          const g = groups.nth(i);
          const summaryIcon = g.locator(":scope > summary > i[data-icon='check-circle']");
          equal(await summaryIcon.evaluate((n) => getComputedStyle(n).color), colors.success, "Recovered group checkmark must be green");
          await g.locator(":scope > summary").press("Enter");
        }
        const recoveredStates = recoveredTurn.locator('.tool-example-row[data-state="Recovered"] .row-state');
        ok((await recoveredStates.count()) >= 3, "Expected recovered tool rows across groups");
        const recoveredColor = await recoveredStates.first().evaluate((n) => getComputedStyle(n).color);
        equal(recoveredColor, colors.amber, "Recovered row status must be warm amber");
        equal(await recoveredTurn.locator('[data-status="fleet_error"], .model-failure').count(), 0, "Recovered turn must contain zero red failure elements");

        // Tier 2: policy refusal, cancellation, pending question, expired question, pending approval in amber
        const attentionTurn = page.locator("#chat-attention");
        for (const text of [
          "Shared memory access wasn’t granted. I used the local notes.",
          "You stopped this turn.",
          "Waiting for your reply",
        ]) {
          const el = attentionTurn.getByText(text, {exact: true});
          equal(await el.evaluate((n) => getComputedStyle(n).color), colors.amber, `Tier 2 '${text}' must be warm amber`);
        }

        const expiredTurn = page.locator("#chat-expired");
        const expiredHeading = expiredTurn.getByText("Question expired — reply to continue", {exact: true});
        equal(await expiredHeading.evaluate((n) => getComputedStyle(n).color), colors.amber, "Expired question heading must be warm amber");
        const composer = page.locator("#message");
        await composer.fill("Keep my existing draft intact.");
        await expiredTurn.getByRole("button", {name: "Reply in chat"}).click();
        ok(await composer.evaluate((el) => el === document.activeElement), "Reply in chat must return focus to composer");
        equal(await composer.inputValue(), "Keep my existing draft intact.", "Reply in chat must preserve composer draft");

        const approvalLabel = page.locator("#restore-write-request .inline-chat-label");
        await checkNeutralInk(approvalLabel, "Approval prompt");
        equal(await approvalLabel.getByText("Pending", {exact: true}).evaluate(n => getComputedStyle(n).color),
          colors.amber, "Pending approval must use warm amber");

        // Tier 3: unresolved failure in red -> confirmed retry demotes to muted row
        const retryTurn = page.locator("#chat-retry");
        const modelFailure = retryTurn.locator(".model-failure");
        equal(await modelFailure.evaluate((n) => getComputedStyle(n).color), colors.failure, "Unresolved failure must be red");
        r.reference = await capture(page.locator("#chat-outcomes"), dir, r.key, "reference");

        let reactSummary = "";
        if (probe) {
          const app = await browser.newPage({...ctxOpts, viewport: {width: 1440, height: 900}});
          try {
            const fleetId = FLEET_ID;
            const failedTurn = {
              ...SCHEDULE_TURN,
              turn_id: "0199a801-1000-7000-8000-0000000000f1",
              fleet_id: fleetId,
              actor: "steer:fixture-owner",
              event_type: "chat",
              status: "fleet_error",
              request_json: JSON.stringify({message: "Verify Linkwarden title fix"}),
              response_text: "",
              failure_label: "provider_timeout",
              failure_detail: "The model timed out.",
              tool_calls: null,
            };
            const repeatedTextNotRetry = {
              ...SCHEDULE_TURN,
              turn_id: "0199a801-1000-7000-8000-0000000000f2",
              fleet_id: fleetId,
              actor: "steer:fixture-owner",
              event_type: "chat",
              status: "processed",
              request_json: JSON.stringify({message: "Verify Linkwarden title fix"}),
              response_text: "Second independent turn with identical text.",
              tool_calls: savedToolTrace([
                {name: "run_command", label: "Ran command", arguments: {command_line: "pnpm test"}, output: ["fail"], status: "failed", exitCode: 1},
                {name: "run_command", label: "Ran command", arguments: {command_line: "pnpm test --runInBand"}, output: ["pass"], status: "succeeded", exitCode: 0},
              ]),
            };
            const expiredGate = {
              gate_id: "expired-title-question",
              fleet_id: fleetId,
              fleet_name: "Chat outcomes",
              workspace_id: WORKSPACE,
              action_id: "ask-punctuation",
              tool_name: "ask_user",
              action_name: "ask",
              gate_type: "question",
              status: "timed_out",
              proposed_action: "Should saved titles keep punctuation?",
              evidence: {},
              blast_radius: "",
              detail: "",
              created_at: "2026-12-08T11:43:00Z",
              expires_at: "2026-12-08T11:44:00Z",
              resolved_at: null,
              resolved_by: "",
              resolved_by_name: "",
            };
            await app.route("**/fleets?*", (route) =>
              route.fulfill({json: {items: [{...FLEET_DETAIL, id: fleetId, name: "Chat outcomes"}], total: 1, next_cursor: null}}),
            );
            await app.route(`**/fleets/${fleetId}/messages?*`, (route) =>
              route.fulfill({json: {items: [failedTurn, repeatedTextNotRetry], total: 2, next_cursor: null}}),
            );
            await app.route(`**/workspaces/${WORKSPACE}/approvals*`, (route) =>
              route.fulfill({json: {items: [expiredGate], next_cursor: null}}),
            );
            await load(app, `${probe}/w/${WORKSPACE}/fleets/${fleetId}?restoreChat=1&approvalRoute=1&acceptanceFleet=Chat%20outcomes`, theme);
            const chat = app.getByRole("log", {name: "Chat"});
            // Repeated message text alone must NOT demote failedTurn!
            await chat.getByRole("alert").first().waitFor();
            equal(await chat.getByText("Previous attempt stopped — retried and succeeded below").count(), 0, "Repeated message text alone must not demote an earlier failure");
            // Recovered tool call inside processed turn must clear red styling and show warm amber inside
            const groupBtn = chat.getByRole("button", {name: /^Tool activity:/}).last();
            await groupBtn.press("Enter");
            const recoveredRow = chat.locator('li[data-state="recovered"]').first();
            await recoveredRow.waitFor();
            const amberNote = recoveredRow.getByText(/Exit 1 \(recovered\)/);
            equal(await amberNote.evaluate((n) => getComputedStyle(n).color), colors.amber, "React recovered tool note must be warm amber");
            // Expired question in React: warm amber + focus return + draft preserved
            const expiredOut = app.getByText("Question expired — reply to continue", {exact: true});
            await expiredOut.waitFor();
            equal(await expiredOut.evaluate((n) => getComputedStyle(n).color), colors.amber, "React expired question must be warm amber");
            const appComposer = app.locator('[data-aui-composer-type="thread"] textarea');
            await appComposer.fill("React draft stays intact.");
            await app.getByRole("button", {name: "Reply in chat", exact: true}).click();
            ok(await appComposer.evaluate((el) => el === document.activeElement), "React Reply in chat must focus composer");
            equal(await appComposer.inputValue(), "React draft stays intact.", "React Reply in chat must preserve draft");
            r.actual = await capture(chat.locator('[data-role="assistant"]').last(), dir, r.key, "target");
            reactSummary = " + React recovered amber, non-retry preservation, and expired question focus/draft verified";
          } finally {
            await app.close();
          }
        }
        r.observed = `Tier 1 amber/green, Tier 2 amber + focus/draft, Tier 3 red verified${reactSummary}`;
      } catch (err) {
        r.observed = message(err);
        recordError(r, message(err));
      } finally {
        await page.close();
      }
      emit(r);
    }

    // 3. Markdown fidelity (streaming, settled, reloaded) + progress sequence (Thinking only on reasoning)
    if (probe) {
      const r = coreResult(
        "chat-outcomes",
        "Chat outcomes",
        "markdown-and-progress",
        "FleetMarkdown rendering (streaming, settled, reload) and progress sequence (Queued -> Working -> Thinking -> tool)",
        theme,
        1440,
        "react-render",
        "Queued -> Working (no Thinking without reasoning) -> Thinking on reasoning chunk -> concrete tool -> streaming/settled/reloaded Markdown (nested lists, bold, italic, code, table, blockquote, checklist, literal JSON).",
      );
      const app = await browser.newPage({...ctxOpts, viewport: {width: 1440, height: 900}});
      try {
        await app.clock.setFixedTime(new Date(TURN_AT));
        const finalRow = {
          ...SCHEDULE_TURN,
          turn_id: STREAM_TURN_ID,
          fleet_id: FLEET_ID,
          workspace_id: WORKSPACE,
          created_at: TURN_AT,
          updated_at: TURN_AT,
          event_type: "chat",
          actor: "steer:fixture-owner",
          request_json: JSON.stringify({message: "Verify Markdown and progress"}),
          response_text: MARKDOWN_SAMPLE,
          tool_calls: null,
          status: "processed",
        };
        let settled = false;
        await app.route("**/fleets/*/messages?*", (route) =>
          route.fulfill({json: {items: settled ? [finalRow] : [], next_cursor: null, total: null}}),
        );
        await app.route(`**/fleets/*/turns/${STREAM_TURN_ID}`, (route) =>
          route.fulfill({json: settled ? finalRow : {...finalRow, status: "received", response_text: null}}),
        );
        await load(app, probe + "?restoreChat=1", theme);
        const transport = probe + "/fixture/conversation/frames";
        await app.waitForFunction(async (url) => (await (await fetch(url)).json()).readers > 0, transport);
        const send = async (kind: string, data: object) => {
          const res = await app.request.post(transport, {
            data: {kind, turn_id: STREAM_TURN_ID, fencing_token: "1", ...data},
          });
          ok(res.ok(), `Failed posting SSE frame ${kind}`);
        };
        const reply = app.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
        const start = {actor: finalRow.actor, event_type: "chat", message: "Verify Markdown and progress", created_at: TURN_AT};
        await send("turn_admitted", start);
        await reply.getByRole("status", {name: "Queued"}).waitFor();
        await send("turn_received", start);
        await reply.getByText("Working", {exact: true}).waitFor();
        // Thinking MUST NOT appear before a reasoning event arrives!
        equal(await reply.getByRole("button", {name: "Thinking", exact: true}).count(), 0, "Thinking appeared without a reasoning event");
        await send("chunk", {
          text_kind: "reasoning",
          text: "Inspecting markdown formatting and literal output.",
          stream_start: true,
          stream_contiguous: true,
          stream_seq: 0,
        });
        await reply.getByRole("button", {name: "Thinking", exact: true}).waitFor();
        await send("tool_call_started", {name: "web_search", call_id: "md-1", args_redacted: {query: "IANA example domains"}});
        await reply.getByText("IANA example domains", {exact: true}).waitFor();
        await send("tool_call_completed", {name: "web_search", call_id: "md-1", status: "succeeded", ms: 220});

        const mid = MARKDOWN_SAMPLE.indexOf("> Blockquote");
        await send("chunk", {text_kind: "answer", text: MARKDOWN_SAMPLE.slice(0, mid), stream_contiguous: true, stream_seq: 1});
        await reply.locator("strong", {hasText: "Summary:"}).waitFor();
        await reply.locator("ol li ul li").first().waitFor();
        await send("chunk", {text_kind: "answer", text: MARKDOWN_SAMPLE.slice(mid), stream_contiguous: true, stream_seq: 2});
        settled = true;
        await send("turn_complete", {...finalRow, final_reply: MARKDOWN_SAMPLE, pending_approvals: 0, fleet_status: "active"});

        const assertMarkdownDom = async (stage: string) => {
          ok((await reply.locator("strong", {hasText: "Summary:"}).count()) > 0, `${stage}: missing bold label`);
          ok((await reply.locator("em", {hasText: "italic emphasis"}).count()) > 0, `${stage}: missing italics`);
          ok((await reply.locator("code.fleet-inline-code", {hasText: "inline_code"}).count()) > 0, `${stage}: missing inline code`);
          ok((await reply.locator("ol li ul li").count()) >= 2, `${stage}: missing nested list`);
          ok((await reply.locator("blockquote").count()) > 0, `${stage}: missing blockquote`);
          ok((await reply.locator("table th").count()) >= 2, `${stage}: missing markdown table`);
          const pre = reply.locator("pre code").first();
          ok((await pre.innerText()).includes('{"command":"pnpm test -- title","literal":true}'), `${stage}: fenced JSON not literal`);
          equal(await reply.locator('input[type="checkbox"]').count(), 2, `${stage}: checklist ticks missing`);
        };
        await assertMarkdownDom("settled");
        r.actual = await capture(reply, dir, r.key, "target");

        // Reload and verify identical settled Markdown persistence
        await app.reload({waitUntil: "domcontentloaded"});
        await app.evaluate(async (t) => {
          document.documentElement.dataset.theme = t;
          await document.fonts.ready;
        }, theme);
        await assertMarkdownDom("reloaded");
        r.observed = "Queued -> Working (no spurious Thinking) -> Thinking (on reasoning) -> tool -> streaming, settled, and reloaded Markdown all verified";
      } catch (err) {
        r.observed = message(err);
        recordError(r, message(err));
      } finally {
        await app.close();
      }
      emit(r);
    }

    // 4. Chrome: ⌘K / Ctrl K, 32px usage ring (1.5px stroke, 7px diamond), mobile Usage menu, exhausted credits
    for (const width of options.widths) {
      const mobile = width < 680;
      const r = coreResult(
        "linkwarden-restore",
        "Restore and verify",
        "chrome-shortcuts-usage",
        mobile
          ? `Mobile chrome (${width}px): Usage menu, narrow wrapping, zero overflow`
          : "Desktop chrome: ⌘K / Ctrl K keycap, 32px usage ring (1.5px stroke, 7px diamond), exhausted credits",
        theme,
        width,
        probe ? "react-render" : "reference",
        mobile
          ? "Desktop ring hidden; Usage available in account menu; zero horizontal overflow."
          : "⌘K on macOS and Ctrl K elsewhere; 32px usage ring matching avatar with 1.5px stroke & 7px diamond; red exhausted-credit state.",
      );
      const size = {width, height: width === 1440 ? 900 : 844};
      const page = await browser.newPage({...ctxOpts, viewport: size});
      try {
        await mount(page, options.reference);
        if (mobile) {
          await load(page, DOCUMENT + "#chat-outcomes", theme);
          const ring = page.locator(".rail .credit-link");
          equal(await ring.isVisible(), false, "Desktop usage ring must stay hidden on mobile");
          await page.locator("#account-toggle").click();
          const usageBtn = page.locator("#account-menu button[data-view='usage']");
          ok(await usageBtn.isVisible(), "Mobile account menu must expose Usage");
          const overflow = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
          equal(overflow, false, `Mobile viewport ${width}px has horizontal overflow`);
          r.reference = await capture(page.locator("#account-menu"), dir, r.key, "reference");
          if (probe) {
            const app = await browser.newPage({...ctxOpts, viewport: size});
            try {
              await load(app, probe + "?alignment=1", theme);
              const rail = app.getByRole("navigation", {name: "Primary"});
              equal(await rail.getByRole("link", {name: "Usage · Credits $5.00"}).isVisible(), false, "React desktop ring must stay hidden on mobile");
              await rail.getByTestId("workspace-switcher").click();
              const menuItem = app.getByRole("menuitem", {name: /^Usage/});
              equal(await menuItem.getAttribute("href"), "/settings/billing");
              r.actual = await capture(app.getByRole("menu").first(), dir, r.key, "target");
            } finally {
              await app.close();
            }
          }
          r.observed = `Mobile ${width}px Usage menu visible, desktop ring hidden, 0 overflow`;
        } else {
          // Verify platform shortcut (MacIntel -> ⌘K, Linux -> Ctrl K) + usage ring geometry + exhausted state
          for (const [platform, keycap] of [
            ["MacIntel", "⌘K"],
            ["Linux x86_64", "Ctrl K"],
          ] as const) {
            const p = await browser.newPage({...ctxOpts, viewport: size});
            try {
              await p.addInitScript(
                (plat) => Object.defineProperty(navigator, "platform", {value: plat, configurable: true}),
                platform,
              );
              await mount(p, options.reference);
              await load(p, DOCUMENT + "#linkwarden-restore", theme);
              equal((await p.locator("#find-fleet kbd").textContent())?.trim(), keycap, `Reference keycap mismatch for ${platform}`);
            } finally {
              await p.close();
            }
          }
          await load(page, DOCUMENT + "#linkwarden-restore", theme);
          const expandNav = page.locator("#expand-nav");
          if ((await expandNav.getAttribute("aria-expanded")) === "false") await expandNav.click();
          const ring = page.locator(".credit-link");
          const avatarBox = await page.locator("#account-toggle .avatar").boundingBox();
          const ringSvgBox = await ring.locator("svg").boundingBox();
          ok(avatarBox && ringSvgBox, "Missing avatar or usage ring");
          equal(Math.round(ringSvgBox.width), 32, "Desktop usage ring width must be 32px");
          equal(Math.round(ringSvgBox.height), 32, "Desktop usage ring height must be 32px");
          equal(Math.round(ringSvgBox.width), Math.round(avatarBox.width), "Usage ring must match avatar size");
          equal(await ring.locator("svg circle").getAttribute("stroke-width"), "1.5");
          equal(await ring.locator("svg rect").getAttribute("width"), "7");
          equal(await ring.locator("svg rect").getAttribute("height"), "7");

          // Exhausted credits in reference
          await load(page, DOCUMENT + "?credits=exhausted#linkwarden-restore", theme);
          const exhaustedRing = page.locator(".credit-link");
          if ((await page.locator("#expand-nav").getAttribute("aria-expanded")) === "false") {
            await page.locator("#expand-nav").click();
          }
          equal(await exhaustedRing.getAttribute("data-exhausted"), "true");
          equal(await exhaustedRing.evaluate((n) => getComputedStyle(n).color), COLORS[theme].failure);
          r.reference = await capture(exhaustedRing, dir, r.key, "reference");

          let reactDetail = "";
          if (probe) {
            for (const [platform, keycap, shortcut] of [
              ["MacIntel", "⌘K", "Meta+k"],
              ["Linux x86_64", "Ctrl K", "Control+k"],
            ] as const) {
              const app = await browser.newPage({...ctxOpts, viewport: size});
              try {
                await app.addInitScript(
                  (plat) => Object.defineProperty(navigator, "platform", {value: plat, configurable: true}),
                  platform,
                );
                await load(app, probe + "?alignment=1", theme);
                const searchBtn = app.getByRole("button", {name: "Search fleets and pages"});
                equal((await searchBtn.locator("kbd").textContent())?.trim(), keycap, `React keycap mismatch for ${platform}`);
                await app.keyboard.press(shortcut);
                await app.getByRole("dialog").waitFor({state: "visible"});
                await app.keyboard.press("Escape");
              } finally {
                await app.close();
              }
            }
            const appEx = await browser.newPage({...ctxOpts, viewport: size});
            try {
              await load(appEx, probe + "?alignment=1&exhausted=1", theme);
              const appRing = appEx.getByRole("link", {name: /Usage.*Credit balance exhausted/});
              equal(await appRing.evaluate((n) => getComputedStyle(n).color), COLORS[theme].failure);
              r.actual = await capture(appRing, dir, r.key, "target");
              reactDetail = " + React ⌘K/Ctrl K, 32px ring, exhausted warning verified";
            } finally {
              await appEx.close();
            }
          }
          r.observed = `⌘K/Ctrl K, 32px ring (1.5px stroke, 7px diamond), exhausted red verified${reactDetail}`;
        }
      } catch (err) {
        r.observed = message(err);
        recordError(r, message(err));
      } finally {
        await page.close();
      }
      emit(r);
    }
  }

  // 5. Explicit Live Execution Boundary row when running offline/reference-only
  if (options.mode !== "workspace") {
    const live = coreResult(
      "tool-audit",
      "Tool walkthrough",
      "live-tool-execution-boundary",
      "Live backend tool execution (separate from visual fixture replay)",
      options.themes[0],
      options.widths[0],
      "live-execution",
      "Live tool execution requires matching live event, arguments, result, and turn status in an authorized workspace.",
    );
    live.observed = "Offline/reference mode cannot prove live execution; run with --workspace <ID>, AFT_UI_AUDIT_STORAGE_STATE, and --map, or execute aft-readiness on dev.";
    recordError(
      live,
      "Live tool execution not executed in offline mode. Visual replay and React fixture rendering do not prove live sandbox calls.",
      "UNVERIFIED",
    );
    emit(live);
  }
}
