// @vitest-environment node
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resolveConfig, type AnalyticsConfig } from "../lib/analytics/config";

const CONFIG_ENTRY = path.resolve(import.meta.dirname, "../lib/analytics/config.ts");

function readConfigExport(mod: unknown): AnalyticsConfig {
  if (typeof mod !== "object" || mod === null || !("PUBLIC_ANALYTICS_CONFIG" in mod)) {
    throw new Error("Bundled module did not export PUBLIC_ANALYTICS_CONFIG");
  }
  const cfg = mod.PUBLIC_ANALYTICS_CONFIG;
  if (
    typeof cfg !== "object"
    || cfg === null
    || !("key" in cfg)
    || !("host" in cfg)
    || !("enabled" in cfg)
    || typeof cfg.key !== "string"
    || typeof cfg.host !== "string"
    || typeof cfg.enabled !== "boolean"
  ) {
    throw new Error("PUBLIC_ANALYTICS_CONFIG shape mismatch");
  }
  return { key: cfg.key, host: cfg.host, enabled: cfg.enabled };
}

async function evaluateBundledConfig(define: Record<string, string>): Promise<{
  config: AnalyticsConfig;
  frozen: boolean;
}> {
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
  const mod: unknown = await import(/* @vite-ignore */ moduleUrl);
  const config = readConfigExport(mod);
  const raw = typeof mod === "object" && mod !== null && "PUBLIC_ANALYTICS_CONFIG" in mod
    ? mod.PUBLIC_ANALYTICS_CONFIG
    : null;
  return { config, frozen: Object.isFrozen(raw) };
}

afterEach(() => {
  vi.unstubAllEnvs();
});

describe("analytics public config static bundle inlining", () => {
  it("inlines key, custom host, and enabled state when runtime process.env is empty", async () => {
    const { config, frozen } = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("  phc_inline_live  "),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify(" https://eu.i.posthog.com "),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": "undefined",
    });
    expect(config).toEqual({
      key: "phc_inline_live",
      host: "https://eu.i.posthog.com",
      enabled: true,
    });
    expect(frozen).toBe(true);
  });

  it("disables analytics when NEXT_PUBLIC_POSTHOG_ENABLED is inlined as false despite a valid key", async () => {
    const { config } = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("phc_inline_live"),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify("https://eu.i.posthog.com"),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": JSON.stringify("false"),
    });
    expect(config.enabled).toBe(false);
    expect(config.key).toBe("phc_inline_live");
  });

  it("keeps analytics disabled when NEXT_PUBLIC_POSTHOG_KEY is empty or whitespace even if enabled is true", async () => {
    const { config } = await evaluateBundledConfig({
      "process.env.NEXT_PUBLIC_POSTHOG_KEY": JSON.stringify("   "),
      "process.env.NEXT_PUBLIC_POSTHOG_HOST": JSON.stringify(""),
      "process.env.NEXT_PUBLIC_POSTHOG_ENABLED": JSON.stringify("true"),
    });
    expect(config).toEqual({
      key: "",
      host: "https://us.i.posthog.com",
      enabled: false,
    });
  });

  it.each([
    ["blank host", "   ", "https://us.i.posthog.com"],
    ["scheme-less host", "us.i.posthog.com", "https://us.i.posthog.com"],
    ["insecure non-localhost http host", "http://evil.example", "https://us.i.posthog.com"],
    ["non-http scheme", "ftp://localhost", "https://us.i.posthog.com"],
    ["javascript scheme", "javascript:alert(1)", "https://us.i.posthog.com"],
    ["url with username", "https://user@us.i.posthog.com", "https://us.i.posthog.com"],
    ["url with password", "https://:pass@us.i.posthog.com", "https://us.i.posthog.com"],
    ["url with query", "https://us.i.posthog.com/?k=v", "https://us.i.posthog.com"],
    ["url with hash", "https://us.i.posthog.com/#frag", "https://us.i.posthog.com"],
    ["local http dev host", "http://localhost:8000", "http://localhost:8000"],
    ["loopback ip http dev host", "http://127.0.0.1:8000", "http://127.0.0.1:8000"],
  ])("normalizes NEXT_PUBLIC_POSTHOG_HOST for %s", (_label, rawHost, expected) => {
    expect(resolveConfig({
      NEXT_PUBLIC_POSTHOG_KEY: "phc_live",
      NEXT_PUBLIC_POSTHOG_HOST: rawHost,
      NEXT_PUBLIC_POSTHOG_ENABLED: "true",
    }).host).toBe(expected);
  });
});
