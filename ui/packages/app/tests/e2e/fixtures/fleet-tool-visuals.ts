import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { catalogToolCases, linkwardenToolCases } from "../../../../../../tests/fixtures/fleet-tool-cases";
import { captureFleetReceipt } from "./fleet-receipt-screenshot";

const screenshotTools = new Set(["request_access", "run_command", "file_write", "http_request", "update_plan", "trigger_list", "wait_agent", "propose_change"]);
const toolCases = {catalog: catalogToolCases, linkwarden: linkwardenToolCases};

async function iconAppearance(icon: Locator) {
  return icon.evaluate(node => {
    const svg = node.matches("svg") ? node : node.querySelector("svg");
    if (!svg) throw new Error("Expected a tool icon");
    const style = getComputedStyle(svg);
    return {paths: Array.from(svg.querySelectorAll("path"), path => path.getAttribute("d")),
      width: style.width, height: style.height, color: style.color};
  });
}

async function compareToolSize(cell: Locator, sample: Locator, description: string) {
  const dimensions = (row: Locator) => row.evaluate(node => {
    const rect = node.getBoundingClientRect();
    return {width: rect.width, height: rect.height, overflow: node.scrollWidth > node.clientWidth + 1};
  });
  const [actual, reference] = await Promise.all([dimensions(cell), dimensions(sample)]);
  expect(actual.overflow, description).toBe(false);
  expect(reference.overflow, description).toBe(false);
  // Fractional line heights can round to adjacent pixels at different offsets.
  expect.soft(Math.abs(actual.width - reference.width), description).toBeLessThanOrEqual(1);
  expect.soft(Math.abs(actual.height - reference.height), description).toBeLessThanOrEqual(1);
}

/** Use the same application-rendered fixtures in local and deployed acceptance runs. */
export async function verifyFleetToolVisuals(page: Page, chatProbe: string, info: TestInfo, scenario: keyof typeof toolCases) {
  const tools = toolCases[scenario];
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(`${chatProbe}?alignment=1&toolCases=${scenario}`);
  const column = page.getByRole("log", {name: "Chat"});
  if (scenario === "catalog") {
    const plan = column.getByRole("region", {name: "Plan", exact: true});
    await plan.locator("summary").click();
    await expect(plan.getByRole("listitem")).toHaveCount(3);
    await expect(plan.getByText("1/3 complete")).toBeVisible();
    const listInset = await plan.getByRole("listitem").first().evaluate(step => {
      const panel = step.closest("details");
      if (!panel) throw new Error("Missing plan disclosure");
      return step.getBoundingClientRect().left - panel.getBoundingClientRect().left;
    });
    expect(listInset).toBeCloseTo(36, 0);
    await captureFleetReceipt(plan, info, `${scenario}-plan`);
    const agents = column.getByRole("region", {name: "Subagents"});
    await agents.getByText("Result").click();
    await expect(agents.getByText("The digests match. Untracked files were included.")).toBeVisible();
    await expect(agents.locator("details p br")).toHaveCount(1);
    await captureFleetReceipt(agents, info, `${scenario}-subagents`);
  }
  await column.getByRole("button", {name: /^Tool activity:/}).click();
  const rows = column.locator("li[data-tool]");
  await expect(rows).toHaveCount(tools.length);
  await expect(rows.locator("[data-tool-duration]")).toHaveCount(0);
  const design = await page.context().newPage();
  const view = scenario === "catalog" ? "linkwarden-tools" : "linkwarden-restore";
  await design.goto(new URL(`../../../../../../docs/human_app.html#${view}`, import.meta.url).href);
  for (const [index, tool] of tools.entries()) {
    const cell = rows.nth(index);
    const control = cell.getByRole("button", {expanded: false}).first();
    await expect(cell).toHaveAttribute("data-tool", tool.name);
    await expect(control).toContainText(rowHeading(tool));
    const sample = scenario === "catalog" ? design.locator(`#tool-case-${tool.name}`) : null;
    await page.mouse.move(0, 0);
    await verifyHeading(cell, control, sample, design, tool, scenario);
    await control.click();
    await verifyResult(cell, tool, scenario);
    if (sample) await verifyExpandedSample(cell, sample, tool);
    if (sample) await sample.locator(":scope > summary").press("Enter");
    if (screenshotTools.has(tool.name)) await captureFleetReceipt(cell, info, `${scenario}-${index}-${tool.name}`);
    await cell.getByRole("button", {expanded: true}).first().click();
  }
  await design.close();
  await expect(page.getByRole("dialog")).toHaveCount(0);
}

type ToolScenario = keyof typeof toolCases;
type ToolCase = (typeof toolCases)[ToolScenario][number];

// The shared cases name a failed call by its outcome; its row names the attempt.
const ATTEMPTS = new Map([["shell", "Ran command"], ["propose_change", "Tried validating and publishing changes"]]);

function rowHeading(tool: ToolCase) {
  // The run already held this access, so nothing was requested.
  if (tool.name === "request_access" && tool.output[0]?.includes("is already available")) {
    return `Confirmed access ${String(tool.arguments.name)}`;
  }
  return (tool.status === "failed" ? ATTEMPTS.get(tool.name) : undefined) ?? tool.label;
}

async function verifyHeading(cell: Locator, control: Locator, sample: Locator | null, design: Page, tool: ToolCase, scenario: ToolScenario) {
  if (sample) {
    await expect(sample.locator(":scope > summary .tool-action > span:first-child")).toHaveText(tool.label);
    const group = sample.locator("xpath=ancestor::details[1]");
    if (!await group.evaluate(node => node.hasAttribute("open"))) await group.locator(":scope > summary").press("Enter");
    if (tool.name === "shell" || tool.name === "run_command") {
      await expect(sample.locator("summary .tool-target")).toHaveText(String(tool.arguments.command ?? tool.arguments.command_line));
    }
    await expect(sample.locator(":scope > summary .row-state"), tool.name).toHaveCount(0);
    await compareToolSize(cell, sample, tool.name + " collapsed");
    const glyph = sample.locator(":scope > summary > i:first-child");
    await expect.poll(() => iconAppearance(control.locator("[data-tool-bullet]")), {message: tool.name}).toEqual(await iconAppearance(glyph));
  }
  if (scenario === "linkwarden" && tool.name === "request_access") {
    const glyph = design.locator("#live-request-access > summary > i:first-child");
    expect(await iconAppearance(control.locator("[data-tool-bullet]"))).toEqual(await iconAppearance(glyph));
  }
  await expect(control.locator("[data-tool-bullet]")).toBeVisible();
  if (scenario === "catalog") {
    if (tool.name === "manage_process") await expect(control).not.toContainText("session 67");
    if (tool.name === "file_read" || tool.name === "file_write" || tool.name === "file_edit") await expect(control).toContainText("CAUSE.md");
    if (tool.name === "schedule") await expect(control).toContainText("Check Linkwarden pull request #11.");
  }
}

async function verifyResult(cell: Locator, tool: ToolCase, scenario: ToolScenario) {
  if (tool.name === "task_start" && scenario === "catalog") {
    await expect(cell.locator("[data-command-heading]")).toContainText(String(tool.arguments.title));
    await expect(cell.getByText("Task queued for the next available runner.", {exact: true})).toBeVisible();
  }
  if (tool.name === "file_edit") await expect(cell.locator("[data-diff=added]")).toContainText("Title check");
  if (tool.name === "manage_process" && tool.exitCode === 0) await expect(cell.locator("[data-command-outcome]")).toHaveText("exit 0");
  const geometry = await cell.evaluate(node => {
    const column = node.closest('[role="log"]')?.getBoundingClientRect();
    if (!column) throw new Error("Missing tool log");
    const row = node.getBoundingClientRect();
    return {inside: row.left >= column.left - 1 && row.right <= column.right + 1, scrollsAcross: node.scrollWidth > node.clientWidth + 1};
  });
  expect(geometry, tool.name).toEqual({inside: true, scrollsAcross: false});
  await expect(cell).not.toContainText("{}");
}

async function verifyExpandedSample(cell: Locator, sample: Locator, tool: ToolCase) {
  await sample.locator(":scope > summary").press("Enter");
  await expect(sample.locator(".trace-detail > *").first()).toBeVisible();
  if (tool.name === "screenshot") {
    for (const row of [cell, sample]) {
      const capture = row.getByText("Capture details");
      const receipt = row.getByText("Attached a screenshot (75610 bytes, image/png)", {exact: false});
      await expect(receipt).toBeHidden();
      await capture.click();
      await expect(receipt).toBeVisible();
      await capture.click();
      await expect(row.getByRole("img")).toHaveCount(0);
    }
  }
  await compareToolSize(cell, sample, tool.name + " expanded");
  if (tool.name === "notify") {
    const copy = cell.locator("[data-compact-result] [data-slot=copy-button]");
    const recorded = cell.getByRole("button", {name: "Recorded input"});
    await expect(copy).toBeVisible();
    await recorded.evaluate(button => button.scrollIntoView({block: "center", behavior: "instant"}));
    await expect.poll(() => recorded.evaluate(button => {
      const rect = button.getBoundingClientRect();
      return button.contains(document.elementFromPoint(rect.right - 16, rect.top + rect.height / 2));
    })).toBe(true);
  }
  if (tool.name === "run_command" || tool.name === "mcp__docs__lookup") {
    for (const label of tool.name === "run_command" ? ["Command options"] : ["Arguments", "Result"]) {
      const summary = cell.locator("summary").filter({hasText: label});
      const caret = summary.locator(":scope > svg:last-child");
      await expect(caret).toBeVisible();
      expect(await caret.evaluate(icon => {
        if (!icon.parentElement) throw new Error("Missing disclosure row");
        return icon.parentElement.getBoundingClientRect().right - icon.getBoundingClientRect().right;
      })).toBeLessThanOrEqual(8);
      await summary.press("Enter");
      await expect(summary.locator("..").locator("pre").first()).toBeVisible();
      await summary.press("Enter");
      await expect(summary.locator("..").locator("pre").first()).toBeHidden();
    }
  }
  if (tool.name === "update_plan") {
    await expect(cell.locator("[data-tool-duration]")).toHaveText("Duration 264ms");
    await expect(sample.locator(".log-meta")).toHaveText("Duration 264ms");
    await expect(sample.locator(".tool-plan li")).toHaveCount(3);
    const states = await sample.locator(".tool-plan li").evaluateAll(steps => steps.map(step => step.getAttribute("data-step-state")));
    expect(await cell.locator("[data-plan-step]").evaluateAll(steps => steps.map(step => step.getAttribute("data-plan-step")))).toEqual(states);
    await expect(cell.getByRole("button", {name: "Recorded input", expanded: false})).toBeVisible();
    await expect(cell.locator("pre")).toHaveCount(0);
  }
}
