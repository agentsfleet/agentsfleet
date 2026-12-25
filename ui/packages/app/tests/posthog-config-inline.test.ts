// @vitest-environment node
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resolveConfig, type AnalyticsConfig } from "../lib/analytics/config";

const CONFIG_ENTRY = path.resolve(import.meta.dirname, "../lib/analytics/config.ts");

async function evaluateBundledConfig(define: Record<string, string>): Promise<AnalyticsConfig> {
  const build = await Bun.build({
    entrypoints: [CONFIG_ENTRY],
    target: "browser",
    format: "esm",
    define,
  });
  expect(build.success).toBe(true);
  const bundledCode = await build.outputs[0]?.text();
  expect(bundledCode).toBeTruthy();

  // Clear runtime process.env before importing the compiled browser module so
  // only compile-time inlined NEXT_PUBLIC_POSTHOG_* literals can supply values.
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", undefined);
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_HOST", undefined);
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_ENABLED", undefined);
  const moduleUrl = `data:text/javascript;base64,${Buffer.from(bundledCode ?? "", "utf8").toString("base64")}`;
  const mod = (await import(/* @vite-ignore */ moduleUrl)) as {
    PUBLIC_ANALYTICS_CONFIG: AnalyticsConfig;
  };
  return mod.PUBLIC_ANALYTICS_CONFIG;
}

afterEach(() => {
  vi.unstubAllEnvs();
});

describe("analytics public config static bundle inlining", () => {
  it("inlines key, custom host, and enabled state when runtime process.env is empty", async () => {
    const cfg = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("  phc_inline_live  "),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify(" https://eu.i.posthog.com "),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": "undefined",
    });
    expect(cfg).toEqual({
      key: "phc_inline_live",
      host: "https://eu.i.posthog.com",
      enabled: true,
    });
    expect(Object.isFrozen(cfg)).toBe(true);
  });

  it("disables analytics when NEXT_PUBLIC_POSTHOG_ENABLED is inlined as false despite a valid key", async () => {
    const cfg = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("phc_inline_live"),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify("https://eu.i.posthog.com"),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": JSON.stringify("false"),
    });
    expect(cfg.enabled).toBe(false);
    expect(cfg.key).toBe("phc_inline_live");
  });

  it("keeps analytics disabled when NEXT_PUBLIC_POSTHOG_KEY is empty or whitespace even if enabled is true", async () => {
    const cfg = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("   "),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify(""),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": JSON.stringify("true"),
    });
    expect(cfg).toEqual({
      key: "",
      host: "https://us.i.posthog.com",
      enabled: false,
    });
  });

  it("falls back to the default PostHog host when NEXT_PUBLIC_POSTHOG_HOST is blank", () => {
    expect(resolveConfig({
      NEXT_PUBLIC_POSTHOG_KEY: "phc_live",
      NEXT_PUBLIC_POSTHOG_HOST: "   ",
      NEXT_PUBLIC_POSTHOG_ENABLED: "true",
    })).toEqual({
      key: "phc_live",
      host: "https://us.i.posthog.com",
      enabled: true,
    });
  });
});
