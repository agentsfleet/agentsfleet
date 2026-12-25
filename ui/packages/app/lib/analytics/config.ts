const POSTHOG_DEFAULT_HOST = "https://us.i.posthog.com";

export type AnalyticsConfig = Readonly<{
  key: string;
  host: string;
  enabled: boolean;
}>;

export function resolveConfig(env: Record<string, string | undefined>): AnalyticsConfig {
  const key = (env.NEXT_PUBLIC_POSTHOG_KEY ?? "").trim();
  const rawHost = (env.NEXT_PUBLIC_POSTHOG_HOST ?? "").trim();
  const host = rawHost.length > 0 ? rawHost : POSTHOG_DEFAULT_HOST;
  const enabled = boolFromEnv(env.NEXT_PUBLIC_POSTHOG_ENABLED, key.length > 0) && key.length > 0;
  return Object.freeze({ key, host, enabled });
}

// Static dot-access literals are required so Next.js / Turbopack inlines
// NEXT_PUBLIC_* values into browser bundles; passing bare `process.env`
// evaluates to `{}` at runtime in client chunks.
export const PUBLIC_ANALYTICS_CONFIG: AnalyticsConfig = resolveConfig({
  NEXT_PUBLIC_POSTHOG_KEY: process.env.NEXT_PUBLIC_POSTHOG_KEY,
  NEXT_PUBLIC_POSTHOG_HOST: process.env.NEXT_PUBLIC_POSTHOG_HOST,
  NEXT_PUBLIC_POSTHOG_ENABLED: process.env.NEXT_PUBLIC_POSTHOG_ENABLED,
});

function boolFromEnv(value: string | undefined, fallback: boolean): boolean {
  if (value == null || value === "") return fallback;
  const normalized = value.trim().toLowerCase();
  return !(normalized === "0" || normalized === "false" || normalized === "off" || normalized === "no");
}
