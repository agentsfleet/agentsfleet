import { runFleetctl } from "./cli.js";

interface SeedResult {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
}

type SecretRunner = (
  args: ReadonlyArray<string>,
  opts: {
    readonly env: Readonly<Record<string, string>>;
    readonly timeoutMs: number;
  },
) => Promise<SeedResult>;

interface SeedEntry {
  readonly kind?: string;
  readonly data: Readonly<Record<string, string>>;
}

const PLATFORM_SECRET_PAYLOADS: Readonly<Record<string, SeedEntry>> = {
  fly: { data: { host: "api.fly.io", token: "acceptance-placeholder" } },
  upstash: { data: { host: "api.upstash.com", token: "acceptance-placeholder" } },
  slack: { data: { host: "slack.com", token: "acceptance-placeholder" } },
  github: { kind: "webhook_secret", data: { webhook_secret: "acceptance-placeholder" } },
};

export async function ensurePlatformSecretsSeeded(
  env: Readonly<Record<string, string>>,
  remainingTimeoutMs: () => number,
  run: SecretRunner = runFleetctl,
): Promise<void> {
  for (const [name, entry] of Object.entries(PLATFORM_SECRET_PAYLOADS)) {
    const args = [
      "secrets", "create", name,
      ...(entry.kind ? ["--kind", entry.kind] : []),
      "--data", JSON.stringify(entry.data), "--json",
    ];
    const result = await run(args, { env, timeoutMs: remainingTimeoutMs() });
    if (result.code !== 0) {
      throw new Error(`platform secret seed failed for ${name}: ${result.stderr.trim() || result.stdout.trim()}`);
    }
  }
}
