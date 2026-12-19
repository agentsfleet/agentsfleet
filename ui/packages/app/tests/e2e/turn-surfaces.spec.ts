import { checkFleetScreenshots } from "./fixtures/fleet-receipt-screenshot";
import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

// Use the same font rasterization for the two Linux Chromium captures.
test.use({launchOptions: {args: ["--font-render-hinting=full", "--disable-skia-runtime-opts"]}});

const typography = ["font-size", "line-height", "font-weight", "color"];
const palette = ["background-color", "border-top-color", "border-top-width", "border-radius"];
const padding = ["padding-top", "padding-right", "padding-bottom", "padding-left"];

async function compare(actual: Locator, reference: Locator, properties: readonly string[]) {
  const styles = (node: Locator) => node.first().evaluate((el, names) => {
    const css = getComputedStyle(el);
    return Object.fromEntries(names.map(key => [key, css.getPropertyValue(key)]));
  }, properties);
  await expect.poll(() => styles(actual), {message: actual.toString()}).toEqual(await styles(reference));
}

async function pair(app: Page, ref: Page, query: string, hash: string, base: string) {
  await Promise.all([app.goto(base + query), ref.goto(new URL("../../../../../docs/human_app.html#" + hash, import.meta.url).href)]);
  await Promise.all([app, ref].map(p => p.evaluate(async () => { await document.fonts.ready; })));
}

async function theme(pages: Page[], value: string) {
  for (const page of pages) await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, value);
}

async function capture(element: Locator, name: string, info: TestInfo) {
  await element.evaluate(node => {
    node.scrollIntoView({block: "start", behavior: "instant"});
    const viewport = node.closest(".fleet-thread-viewport");
    if (viewport) viewport.scrollBy({top: -8, behavior: "instant"});
  });
  await element.screenshot({path: info.outputPath(name + ".png"), animations: "disabled", scale: "css"});
}

async function edges(element: Locator) {
  const rect = await element.first().boundingBox();
  if (!rect) throw new Error(`No bounds for ${element.toString()}`);
  return rect;
}

test.beforeEach(async ({page, isMobile}) => {
  await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1440, height: 1000});
  await page.emulateMedia({reducedMotion: "reduce"});
});

test("conversation turns and composer edges match the reference", async ({page, chatProbe, isMobile}, info) => {
  const ref = await page.context().newPage();
  await ref.setViewportSize(page.viewportSize()!);
  await pair(page, ref, "?visual=1&state=wake-up", "scheduled", chatProbe);
  const portrait = page.locator('[data-slot="guffy-avatar"]').first();
  await expect(portrait).toHaveCSS("width", "28px");
  await compare(portrait, ref.locator(".assistant-turn .guffy-portrait").first(),
    ["width", "height", "background-size", "background-position"]);
  if (!isMobile) {
    for (const avatar of [portrait, ref.locator(".assistant-turn .guffy-portrait").first()]) {
      const surface = avatar.page();
      await surface.emulateMedia({reducedMotion: "no-preference"});
      await avatar.hover();
      await expect(avatar).toHaveCSS("animation-name", "guffy-nod");
      await expect(avatar).toHaveCSS("animation-iteration-count", "1");
      await surface.emulateMedia({reducedMotion: "reduce"});
      await expect(avatar).toHaveCSS("animation-name", "none");
    }
  }
  const actual = ["[data-conversation-date]", "[data-role=user] .bg-muted", "[data-role=user] time", "[data-testid=chat-message-header]", "[data-role=assistant] p", ".fleet-composer-surface"];
  const reference = [".day-marker", ".user-bubble", ".user-turn .message-meta", ".assistant-turn .message-meta", ".assistant-turn > p", ".composer"];
  for (const mode of ["dark", "light"]) {
    await theme([page,ref], mode);
    await page.locator("textarea").first().blur();
    await ref.locator(".composer textarea").blur();
    for (const [a,b,props] of [
      [actual[1]!, reference[1]!, [...padding,...palette]],
      ["[data-role=user] p", ".user-bubble p", typography],
      ["[data-testid=chat-message-header] [data-testid=fleet-message-sender] span", ".message-meta strong", typography],
      ["[data-testid=chat-message-header] time", reference[3]!, typography],
      [actual[4]!, reference[4]!, typography],
      [actual[5]!, reference[5]!, [...palette,...padding]],
      ["[data-composer-part=hint]", ".composer-caption", typography],
      [".fleet-composer-surface textarea", ".composer textarea", typography],
    ] as const) await compare(page.locator(a),ref.locator(b),props);
    const geometry = async (p: Page, selectors: string[]) => {
      const boxes = await Promise.all(selectors.map(sel => edges(p.locator(sel))));
      return boxes.map((box,i) => i > 0 && i < 5 ? Math.round(box.y - boxes[i-1]!.y - boxes[i-1]!.height) : [box.x,box.width]);
    };
    expect(await geometry(page,actual)).toEqual(await geometry(ref,reference));
    for (const [surface, name, anchor] of [[page, "app", actual[1]!], [ref, "reference", reference[1]!]] as const) {
      await surface.locator(anchor).first().evaluate(el => el.scrollIntoView({block:"start",behavior:"instant"}));
      await surface.screenshot({path: info.outputPath(`${name}-turns-${mode}.png`), animations: "disabled", scale: "css"});
    }
    await page.locator(".fleet-composer-surface textarea").focus();
    await ref.locator(".composer textarea").focus();
    await compare(page.locator(".fleet-composer-surface"),ref.locator(".composer"),["border-top-color","outline-style"]);
  }
  await ref.close();
});

test("task activity uses the reference log frame, headers and footers", async ({page, chatProbe}, info) => {
  const ref = await page.context().newPage();
  await ref.setViewportSize(page.viewportSize()!);
  await pair(page,ref,"?alignment=1&toolCases=linkwarden","linkwarden-restore",chatProbe);
  const task = page.getByRole("region",{name:"Task activity",exact:true});
  const design = ref.locator("#restore-activity-lines").locator("xpath=ancestor::section[1]");
  for (const mode of ["dark", "light"]) {
    await theme([page,ref], mode);
    for (const [a,b,props] of [
      ["[data-dashboard-panel]", ".chat-log", palette],
      ["[data-dashboard-panel]>div:first-child", "header", [...padding,...typography,"height","gap"]],
      ["[data-dashboard-panel]>div:first-child>svg", "header>i", ["width","height","color"]],
      ["ol", "pre", [...typography,...padding]],
      ["[data-dashboard-panel]>div:last-child", "footer", [...typography,...padding,"border-top-color"]],
    ] as const) await compare(task.locator(a),design.locator(b),props);
    await capture(task,`app-task-${mode}`,info);
    await capture(design,`reference-task-${mode}`,info);
  }
  await task.getByRole("button",{name:"Show all"}).press("Enter");
  await expect(task.getByRole("listitem")).toHaveCount(4);
  await ref.close();
});

async function loadHeadingFont(label: Locator) {
  await label.evaluate(async node => {
    const {fontWeight, fontSize, fontFamily} = getComputedStyle(node);
    const font = `${fontWeight} ${fontSize} ${fontFamily}`;
    const faces = await document.fonts.load(font, node.textContent ?? "");
    if (!faces.length) throw new Error(`Missing subagent font ${font}`);
    await document.fonts.ready;
  });
}

test("delegated assignment and hand-back retain reference typography and disclosures", async ({page,chatProbe},info) => {
  const ref = await page.context().newPage();
  await ref.setViewportSize(page.viewportSize()!);
  await ref.emulateMedia({reducedMotion: "reduce"});
  await pair(page,ref,"?alignment=1&toolCases=title-comparison","guffbolt-review",chatProbe);
  const agents = page.getByRole("log",{name:"Chat"}).getByRole("region",{name:"Subagents",exact:true});
  const helper = ref.getByRole("region",{name:"Subagent 1",exact:true});
  const heading = agents.locator("li > div:first-child span:first-child");
  await expect(heading).toHaveText("Subagent 1");
  await expect(helper.locator(".helper-heading strong")).toHaveText("Subagent 1");
  await expect(heading.locator("svg")).toHaveCSS("width","16px");
  await expect(heading.locator("svg")).toHaveCSS("height","16px");
  await agents.locator("summary").press("Enter");
  await helper.locator("summary").last().press("Enter");
  await Promise.all([heading, helper.locator(".helper-heading strong")].map(loadHeadingFont));
  for (const mode of ["dark","light"]) {
    await theme([page,ref],mode);
    const purple = mode === "dark" ? "rgb(194, 182, 255)" : "rgb(102, 82, 154)";
    await expect(heading).toHaveCSS("color",purple);
    await expect(heading.locator("svg")).toHaveCSS("color",purple);
    await expect(agents.locator("ul > li")).toHaveCSS("border-inline-start-color",purple);
    // Focus on neutral content so hover and focus emphasis do not tint the compared labels.
    await page.mouse.move(0,0);
    await ref.mouse.move(0,0);
    await agents.locator("summary").blur();
    await helper.locator("summary").last().blur();
    await compare(agents.locator("ul > li"),helper,[...padding,"border-inline-start-width","border-inline-start-color","width","height"]);
    await compare(agents.getByRole("button",{name:"Read full assignment"}),helper.locator(".helper-assignment summary"),[...typography,"height"]);
    for (const [a,b,props] of [
      ["li > div:first-child span:first-child",".helper-heading strong",typography],
      ["li > div:first-child span:last-child",".helper-heading small",typography],
      ["li > div:first-child svg",".helper-heading i",["height","color"]],
      ["li p",".assignment-preview",typography],
      ["summary","details:last-child > .chat-disclosure",[...typography,"height","gap"]],
      ["details ol",".subagent-report ol",["padding-inline-start"]],
    ] as const) await compare(agents.locator(a),helper.locator(b),props);
    const gap = async (rows: Locator) => {
      const first = await edges(rows.first()), second = await edges(rows.nth(1));
      return second.y - first.y - first.height;
    };
    expect(await gap(agents.locator("details ol li"))).toBe(await gap(helper.locator(".subagent-report ol li")));
    await capture(agents,`app-subagent-${mode}`,info);
    await capture(helper,`reference-subagent-${mode}`,info);
    await checkFleetScreenshots(helper,agents,`subagent-${mode}`);
  }
  await ref.close();
});

test("expanded plan and shell use their recorded panel and step geometry", async ({page,chatProbe},info) => {
  const ref = await page.context().newPage();
  await ref.setViewportSize(page.viewportSize()!);
  await pair(page,ref,"?alignment=1&toolCases=catalog","linkwarden-tools",chatProbe);
  const chat = page.getByRole("log",{name:"Chat"});
  await chat.getByRole("button",{name:/^Tool activity:/}).press("Enter");
  for (const name of ["shell", "update_plan"]) {
    const row = chat.locator(`[data-tool="${name}"]`).first();
    const sample = ref.locator(`#tool-case-${name}`);
    await row.locator("[data-command-heading]").locator("..").press("Enter");
    await sample.locator("xpath=ancestor::details[1]/summary").press("Enter");
    await sample.locator(":scope > summary").press("Enter");
    const panel = row.locator("[data-dashboard-panel]").first();
    const design = sample.locator(".chat-log");
    const panelInsets = async (row: Locator, panel: Locator, control: Locator) => {
      const bounds = await edges(row), frame = await edges(panel), heading = await edges(control);
      return [frame.x - bounds.x, bounds.x + bounds.width - frame.x - frame.width, frame.y - heading.y - heading.height];
    };
    const appInsets = await panelInsets(row,panel,row.locator("[data-command-heading]").locator(".."));
    const referenceInsets = await panelInsets(sample,design,sample.locator(":scope > summary"));
    expect(appInsets).toEqual(referenceInsets);
    for (const mode of ["dark","light"]) {
      await theme([page,ref],mode);
      await compare(panel,design,palette);
      await compare(panel.locator(":scope > div").first(),design.locator("header"),[...padding,"height","gap","font-size","color"]);
      await compare(panel.locator(":scope > div > svg").first(),design.locator("header i").first(),["width","height","color"]);
      if (name === "update_plan") {
        const steps = row.locator("[data-plan-step]"), expected = sample.locator("[data-step-state]");
        await expect(steps).toHaveCount(3);
        for (let i = 0; i < 3; i++) {
          await compare(steps.nth(i),expected.nth(i),["padding-block","gap","align-items","height"]);
          await compare(steps.nth(i).locator(":scope > :first-child"),expected.nth(i).locator("i"),["width","height","color"]);
        }
      }
      await capture(panel,`app-${name}-${mode}`,info);
      await capture(design,`reference-${name}-${mode}`,info);
    }
  }
  await ref.close();
});
