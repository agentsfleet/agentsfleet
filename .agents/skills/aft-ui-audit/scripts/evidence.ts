import type {Locator, Page} from "@playwright/test";
import type {Result, Shot} from "./model";
import {readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {digest} from "./manifest";
import {recordError} from "./model";

export async function capture(element: Locator, dir: string, key: string, side: string): Promise<Shot> {
  const image = "images/" + digest(key) + "-" + side + ".png";
  await element.waitFor();
  await element.evaluate((node) => node.scrollIntoView({block: "center", behavior: "instant"}));
  await element.scrollIntoViewIfNeeded();
  await element.page().mouse.move(0, 0);
  await element.page().evaluate(async () => {
    await document.fonts.ready;
  });
  const metrics = await element.evaluate((node) => {
    const rect = node.getBoundingClientRect();
    const style = getComputedStyle(node);
    const properties = [
      "color",
      "background-color",
      "border-top-color",
      "font-family",
      "font-size",
      "font-weight",
      "line-height",
      "padding",
      "border-radius",
    ];
    return {
      style: Object.fromEntries(properties.map((p) => [p, style.getPropertyValue(p)])),
      width: Math.round(rect.width),
      height: Math.round(rect.height),
      overflow: node.scrollWidth > node.clientWidth + 1,
      roles: [...node.querySelectorAll("[role],button,summary,a[href],input")]
        .filter((n) => n.getClientRects().length)
        .map((n) => n.getAttribute("role") ?? (n.matches("summary") ? "button" : n.tagName.toLowerCase())),
      text: (node as HTMLElement).innerText,
    };
  });
  const {text, ...layout} = metrics;
  const png = await element.screenshot({path: join(dir, image), animations: "disabled", scale: "css"});
  return {...layout, image, sha256: digest(png), textHash: digest(text)};
}

export async function compareImages(page: Page, dir: string, result: Result, baseline?: string, prior?: Result) {
  const current = result.actual ?? result.reference;
  if (!current) return;
  if (current.overflow || result.reference?.overflow) recordError(result, "Horizontal overflow");
  if (result.actual && result.reference) {
    const pair = await diff(page, dir, result.reference, dir, result.actual, result.key, "target");
    result.diff = pair.path;
    result.pixels = pair.pixels;
    const issues = [];
    if (pair.pixels) issues.push("pixels");
    if (result.reference.textHash !== result.actual.textHash) issues.push("visible text");
    if (JSON.stringify(result.reference.roles) !== JSON.stringify(result.actual.roles)) issues.push("role order");
    if (issues.length) recordError(result, "Review differences in " + issues.join(", "), "MANUAL");
  }
  if (!baseline) return;
  const old = prior?.actual ?? prior?.reference;
  if (!old) return recordError(result, "No matching baseline evidence", "BLOCKED");
  const pair = await diff(page, baseline, old, dir, current, result.key, "previous");
  result.previousPixels = pair.pixels;
  result.previousDiff = pair.path;
  if (pair.pixels || current.textHash !== old.textHash || JSON.stringify(current.roles) !== JSON.stringify(old.roles))
    recordError(result, "Screenshot, visible text or control order changed since baseline");
}

function encoded(dir: string, shot: Shot) {
  if (!/^images\/[0-9a-f]+-(reference|target)\.png$/.test(shot.image)) throw new Error("Invalid evidence path");
  const bytes = readFileSync(join(dir, shot.image));
  if (digest(bytes) !== shot.sha256) throw new Error("Evidence image digest mismatch");
  return "data:image/png;base64," + bytes.toString("base64");
}

async function diff(page: Page, source: string, left: Shot, out: string, right: Shot, key: string, side: string) {
  const a = encoded(source, left),
    b = encoded(out, right);
  if (left.sha256 === right.sha256) return {pixels: 0};
  const data = await page.evaluate(
    async ([a, b]) => {
      const [l, r] = await Promise.all(
        [a, b].map(async (src) => {
          const image = new Image();
          image.src = src;
          await image.decode();
          return image;
        }),
      );
      const canvas = document.createElement("canvas");
      const w = (canvas.width = Math.max(l.width, r.width)),
        h = (canvas.height = Math.max(l.height, r.height));
      const ctx = canvas.getContext("2d", {willReadFrequently: true})!;
      const pixelsOf = (img: HTMLImageElement) => {
        ctx.clearRect(0, 0, w, h);
        ctx.drawImage(img, 0, 0);
        return ctx.getImageData(0, 0, w, h);
      };
      const image = pixelsOf(l),
        other = pixelsOf(r);
      const first = new Uint32Array(image.data.buffer),
        second = new Uint32Array(other.data.buffer);
      let pixels = 0;
      for (let i = 0; i < first.length; i++) {
        if (first[i] !== second[i]) {
          image.data.set([240, 65, 109, 255], i * 4);
          pixels++;
        } else image.data[i * 4 + 3] = 65;
      }
      ctx.putImageData(image, 0, 0);
      return {pixels, content: canvas.toDataURL().split(",")[1]};
    },
    [a, b],
  );
  const path = "images/" + digest(key) + "-" + side + "-diff.png";
  writeFileSync(join(out, path), Buffer.from(data.content, "base64"));
  return {pixels: data.pixels, path};
}
