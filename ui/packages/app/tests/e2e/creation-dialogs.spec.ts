import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";

async function primaryColors(dialog: Locator) {
  const action = dialog.locator('button[type="submit"]');
  await expect(action).toBeEnabled();
  await expect(action).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  return action.evaluate(node => {
    const {backgroundColor, color} = getComputedStyle(node);
    return {backgroundColor, color};
  });
}

for (const theme of ["dark", "light"]) {
  test(`creation dialog actions share colors and secret values stay masked in ${theme} mode`, async ({page, chatProbe}, info) => {
    async function open(route: string, name: string) {
      await page.goto(chatProbe + route);
      await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      await page.getByRole("button", {name, exact: true}).click();
      const dialog = page.getByRole("dialog", {name, exact: true});
      await expect(dialog).toBeVisible();
      return dialog;
    }

    const key = await open("?accountSettings=1", "Create API key");
    await key.getByRole("textbox", {name: "Name"}).fill("release-checks");
    const colors = await primaryColors(key);
    await key.getByRole("button", {name: "Cancel"}).click();
    await page.getByTestId("workspace-switcher").click();
    await page.getByRole("menuitem", {name: /^Switch workspace:/}).focus();
    await page.keyboard.press("ArrowRight");
    await page.getByRole("menuitem", {name: "Create workspace"}).click();
    const workspace = page.getByRole("dialog", {name: "Create workspace"});
    await expect.poll(() => primaryColors(workspace)).toEqual(colors);

    const model = await open("?resources=1", "Create model");
    await model.getByRole("combobox", {name: "Provider", exact: true}).click();
    await page.getByRole("option", {name: "Fireworks", exact: true}).click();
    await model.getByRole("combobox", {name: "Model", exact: true}).click();
    await page.getByRole("option", {name: /GLM 5.2/}).click();
    await model.getByRole("radio", {name: "Use saved key"}).click();
    await model.getByRole("combobox", {name: "Saved key"}).click();
    await page.getByRole("option", {name: "Fireworks workspace"}).click();
    await expect.poll(() => primaryColors(model)).toEqual(colors);

    const secret = await open("?resourcePages=1&resource=secrets&parity=1", "Add secret");
    await secret.getByLabel("Name", {exact: true}).fill("release");
    const value = secret.getByLabel("Token", {exact: true});
    await expect(value).toHaveAttribute("type", "password");
    await value.fill("example-only");
    await expect.poll(() => primaryColors(secret)).toEqual(colors);
    await page.screenshot({path: info.outputPath(`secret-${theme}.png`), animations: "disabled", scale: "css"});
    await secret.getByText("Custom headers", {exact: true}).click();
    await expect(secret.getByLabel("Header 1 value")).toHaveAttribute("type", "password");
    await secret.getByRole("button", {name: "Add header"}).click();
    await expect(secret.getByLabel("Header 2 value")).toHaveAttribute("type", "password");
    expect(await secret.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
    await secret.getByRole("button", {name: "Cancel"}).click();
    await expect(page.getByRole("button", {name: "Add secret"})).toBeFocused();
  });
}

// Sample the first frame containing a dialog. Waiting for a locator alone misses
// a heading-only paint while a form chunk is still downloading.
async function observeOpening(opener: Locator) {
  await opener.evaluate(button => {
    button.addEventListener("click", () => {
      const start = performance.now();
      function sample() {
        const dialog = document.querySelector<HTMLElement>('[role="dialog"][data-state="open"]');
        if (!dialog) return void requestAnimationFrame(sample);
        dialog.dataset.firstHeight = String(dialog.offsetHeight);
        dialog.dataset.firstInput = String(Boolean(dialog.querySelector('form input:enabled:not([type="hidden"])')));
        dialog.dataset.openMs = String(Math.round(performance.now() - start));
      }
      requestAnimationFrame(sample);
    }, {once: true});
  });
}

// Value: protects=usable first frame and steady controls even while providers load;
// fails_when=opening paints just a heading; why_new=existing flows wait for ready;
// seam=browser frame and deferred catalogue; no_claim=live service latency.
test("settings dialogs open with editable fields on the first frame and reopen cleanly", async ({page, chatProbe}, info) => {
  const catalogue = Promise.withResolvers<void>();
  await page.route("**/fixture/catalogue", async route => {
    await catalogue.promise;
    await route.fulfill({status: 204});
  });
  for (const [name, label, route] of [
    ["Create model", "Key name", "?resources=1&holdCatalogue=1"],
    ["Create API key", "Name", "?accountSettings=1"],
    ["Invite member", "Email address", "?resources=1"],
  ] as const) {
    await page.goto(chatProbe + route);
    if (name === "Invite member") await page.getByRole("button", {name: "Team", exact: true}).click();
    const opener = page.getByRole("button", {name, exact: true});
    const dialog = page.getByRole("dialog");
    const field = dialog.getByRole("textbox", {name: label, exact: true});
    for (const attempt of ["first", "repeat"]) {
      await observeOpening(opener);
      if (attempt === "first") await opener.click();
      else await opener.press("Enter");
      await expect(dialog).toHaveAttribute("data-first-input", "true");
      await expect(field).toHaveValue("");
      await field.fill("sample");
      if (name === "Create model") {
        const provider = dialog.getByRole("combobox", {name: "Provider", exact: true});
        if (attempt === "first") {
          await expect(provider).toBeDisabled();
          await expect(provider).toContainText("Loading providers");
          catalogue.resolve();
        }
        await expect(provider).toBeEnabled();
      }
      await expect(field).toHaveValue("sample");
      const timing = await dialog.evaluate(node => ({
        ms: Number(node.dataset.openMs), first: Number(node.dataset.firstHeight), settled: node instanceof HTMLElement ? node.offsetHeight : 0,
      }));
      await info.attach(name + " " + attempt, {body: JSON.stringify(timing), contentType: "application/json"});
      expect(Math.abs(timing.first - timing.settled)).toBeLessThanOrEqual(1);
      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
      await expect(opener).toBeFocused();
    }
  }
});
