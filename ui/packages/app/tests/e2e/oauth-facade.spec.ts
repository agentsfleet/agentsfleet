import { expect, type Locator } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

function layout(card: Locator) {
  return card.evaluate(node => {
    const title = node.querySelector("h1,h2");
    const action = node.querySelector("button:last-child:not([aria-expanded])");
    if (!title || !action) throw new Error("Missing approval heading or decision button");
    const cardStyle = getComputedStyle(node);
    const titleStyle = getComputedStyle(title);
    return {padding: cardStyle.paddingLeft, radius: cardStyle.borderRadius, titleSize: titleStyle.fontSize,
      titleLine: titleStyle.lineHeight, titleWeight: titleStyle.fontWeight, titleTracking: titleStyle.letterSpacing,
      actionHeight: action.getBoundingClientRect().height};
  });
}

for (const theme of ["light", "dark"] as const) {
  for (const type of ["device", "callback"] as const) {
    test(`CLI ${type} approval fits the viewport and discloses each scope in ${theme}`, async ({page, chatProbe, isMobile}, info) => {
      if (isMobile) await page.setViewportSize({width: 320, height: 680});
      await page.emulateMedia({colorScheme: theme, reducedMotion: "reduce"});
      await page.goto(`${chatProbe}?oauth=${type}`);
      const title = page.getByRole("heading", {name: "Authorize agentsfleet CLI"});
      await expect(title).toBeVisible();
      await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      const card = page.getByRole("article");
      await expect(card.getByText("release-verification@example.com")).toHaveCSS("font-size", "14px");
      await expect(card.getByRole("heading", {name: "Requested access"})).toHaveCSS("line-height", "16px");
      const requested = card.getByRole("region", {name: "Requested access"});
      const toggle = requested.getByRole("button", {name: "Show scopes"});
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await expect(requested.locator("code:visible")).toHaveCount(0);
      await expect(requested.getByText("Confirm your identity")).toBeVisible();
      await expect(requested.getByText("Read your basic profile, including your name")).toBeVisible();
      await expect(requested.getByText("See your email address and verification status")).toBeVisible();
      await expect(requested.locator('li > svg[aria-hidden="true"]')).toHaveCount(4);
      await expect(requested.locator("code")).toHaveText(["openid", "profile", "email", "offline_access"]);
      await expect(requested.getByText(/Stay signed in until you disconnect/)).toBeVisible();
      await expect(card.getByText("release-verification@example.com")).toBeVisible();
      if (type === "device") {
        await expect(card.getByText("Device code", {exact: true})).toHaveCSS("line-height", "16px");
        const code = card.getByText("ABCD-EFGH", {exact: true});
        await expect(code).toHaveCSS("white-space", "nowrap");
        expect(await code.evaluate(node => node.scrollWidth)).toBeLessThanOrEqual(await code.evaluate(node => node.clientWidth));
      } else {
        await expect(card.getByText("Access goes to a program on this computer.")).toBeVisible();
        await expect(card).not.toContainText("127.0.0.1");
      }
      await expect(card.getByText("If you didn’t start this sign-in, choose Deny.")).toBeVisible();
      const box = await card.boundingBox();
      const viewport = page.viewportSize();
      if (!box || !viewport) throw new Error("Missing approval card or viewport bounds");
      expect(box.x).toBeGreaterThan(0);
      expect(box.x + box.width).toBeLessThan(viewport.width);
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(viewport.width);
      const reference = await page.context().newPage();
      await reference.setViewportSize(viewport);
      const referenceView = type === "device" ? "cli-device-approval" : "cli-browser-approval";
      await reference.goto(new URL(`../../../../../docs/human_app.html#${referenceView}`, import.meta.url).href);
      await reference.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      const example = reference.locator(".cli-auth-card");
      await expect(example.getByRole("heading", {name: "Authorize agentsfleet CLI"})).toBeVisible();
      await expect(example.getByRole("region", {name: "Requested access"})).toHaveText(await requested.innerText(), {useInnerText: true});
      expect(await layout(example)).toEqual(await layout(card));
      const referenceArt = example.getByTestId("cli-connection-art");
      const liveArt = card.getByTestId("cli-connection-art");
      for (const art of [referenceArt, liveArt]) {
        await expect(art).toBeVisible();
        await expect(art).toHaveAttribute("aria-hidden", "true");
      }
      const artHeight = await referenceArt.evaluate(element => element.getBoundingClientRect().height);
      const liveHeight = await liveArt.evaluate(element => element.getBoundingClientRect().height);
      expect(Math.abs(liveHeight - artHeight)).toBeLessThan(1);
      const animation = () => liveArt.locator(".cli-connection-link").first().evaluate(element => getComputedStyle(element, "::after").animationName);
      expect(await animation()).toBe("none");
      await page.emulateMedia({reducedMotion: "no-preference"});
      expect(await animation()).toBe("cli-pair-signal");
      await page.emulateMedia({reducedMotion: "reduce"});
      await page.screenshot({path: info.outputPath(`${type}-approval-${theme}.png`), fullPage: true, scale: "css", animations: "disabled"});

      const deny = card.getByRole("button", {name: "Deny"});
      const allow = card.getByRole("button", {name: "Allow"});
      await expect(deny).toHaveCSS("font-weight", "600");
      await expect(allow).toHaveCSS("font-weight", "600");
      expect(await deny.evaluate(node => node.getBoundingClientRect().height)).toBeGreaterThanOrEqual(44);
      expect(await allow.evaluate(node => node.getBoundingClientRect().height)).toBeGreaterThanOrEqual(44);
      await page.keyboard.press("Tab");
      await expect(toggle).toBeFocused();
      await page.keyboard.press("Enter");
      const hide = requested.getByRole("button", {name: "Hide scopes"});
      await expect(hide).toHaveAttribute("aria-expanded", "true");
      await expect(requested.locator("code:visible")).toHaveText(["openid", "profile", "email", "offline_access"]);
      await example.getByRole("button", {name: "Show scopes"}).click();
      await expect(example.getByRole("region", {name: "Requested access"})).toHaveText(await requested.innerText(), {useInnerText: true});
      await expect(hide).toBeFocused();
      const hideBox = await hide.boundingBox();
      const firstScopeBox = await requested.locator("li").first().boundingBox();
      if (!hideBox || !firstScopeBox) throw new Error("Missing scope toggle or first scope bounds");
      expect(firstScopeBox.y).toBeGreaterThanOrEqual(hideBox.y + hideBox.height + 6);
      await page.keyboard.press("Space");
      await expect(requested.locator("code:visible")).toHaveCount(0);
      await page.keyboard.press("Tab");
      await expect(deny).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(allow).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("heading", {name: "Authorization granted"})).toBeFocused();
      await expect(card.getByText("Return to your terminal to continue. You can close this tab.")).toBeVisible();
      await example.getByRole("button", {name: "Allow"}).click();
      await expect(reference).toHaveURL(type === "device" ? /#cli-device-approved$/ : /#cli-sign-in$/);
      await expect(reference.getByRole("heading", {name: "Authorization granted"})).toBeFocused();
      await expect(reference.getByText(/Return to your terminal to continue/)).toBeVisible();
      const confirmation = await card.boundingBox();
      if (!confirmation) throw new Error("Missing CLI confirmation card");
      expect(confirmation.width).toBe(box.width);
      await page.screenshot({path: info.outputPath(`${type}-confirmation-${theme}.png`), fullPage: true, scale: "css", animations: "disabled"});
      await reference.close();

      await page.reload();
      await expect(title).toBeVisible();
      await page.keyboard.press("Tab");
      await expect(toggle).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(deny).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("heading", {name: "Authorization denied"})).toBeFocused();
      await expect(card.getByText("You can close this tab and return to your terminal.")).toBeVisible();
    });
  }
}

for (const kind of ["metadata", "unknown"]) {
  test(`An app approval discloses its identity and fleet permissions (${kind})`, async ({page, chatProbe, isMobile}) => {
    if (isMobile) await page.setViewportSize({width: 320, height: 680});
    await page.goto(`${chatProbe}?oauth=${kind}`);
    const card = page.getByRole("article");
    await expect(card.getByRole("heading", {name: "Authorize Example"})).toBeVisible();
    await expect(card.getByText(kind === "metadata" ? "Identified by client.example.test"
      : "This app chose its own name. We have not checked it.")).toBeVisible();
    await expect(card.getByText("https://client.example.test/callback")).toBeVisible();
    await expect(card.getByText("See your fleets and their conversations")).toBeVisible();
    await expect(card.getByText(/A fleet can act with the apps and secrets/)).toBeVisible();
    await expect(card.getByText("Stay signed in until you disconnect")).toBeVisible();
    await expect(card.getByRole("button", {name: "Deny"})).toBeEnabled();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(page.viewportSize()?.width);
  });
}
