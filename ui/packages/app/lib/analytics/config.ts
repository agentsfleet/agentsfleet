const POSTHOG_DEFAULT_HOST = "https://us.i.posthog.com";

export type AnalyticsConfig = Readonly<{
  key: string;
  host: string;
  enabled: boolean;
}>;

export function resolveConfig(env: Record<string, string | undefined>): AnalyticsConfig {
  const key = (env.NEXT_PUBLIC_POSTHOG_KEY ?? "").trim();
  const host = parseHost(env.NEXT_PUBLIC_POSTHOG_HOST);
  return Object.freeze({ key, host, enabled: key.length > 0 });
}

// Static dot-access literals are required so Next.js / Turbopack inlines
// NEXT_PUBLIC_* values into browser bundles; passing bare `process.env`
// evaluates to `{}` at runtime in client chunks.
export const PUBLIC_ANALYTICS_CONFIG: AnalyticsConfig = resolveConfig({
  NEXT_PUBLIC_POSTHOG_KEY: process.env.NEXT_PUBLIC_POSTHOG_KEY,
  NEXT_PUBLIC_POSTHOG_HOST: process.env.NEXT_PUBLIC_POSTHOG_HOST,
});

function parseHost(value: string | undefined): string {
  const trimmed = (value ?? "").trim();
  if (trimmed.length === 0) return POSTHOG_DEFAULT_HOST;
  try {
    const parsed = new URL(trimmed);
    if (parsed.username || parsed.password || parsed.search || parsed.hash) {
      return POSTHOG_DEFAULT_HOST;
    }
    if (parsed.protocol === "https:") return trimmed;
    if (parsed.protocol === "http:" && (parsed.hostname === "localhost" || parsed.hostname === "127.0.0.1")) {
      return trimmed;
    }
    return POSTHOG_DEFAULT_HOST;
  } catch {
    return POSTHOG_DEFAULT_HOST;
  }
}
