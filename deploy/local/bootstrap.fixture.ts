import { afterEach, beforeEach, mock, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { z } from "zod";
import { enroll } from "./bootstrap";

export type BootstrapRequest = Parameters<typeof enroll>[0];
export type Handler = (method: string, path: string, body?: unknown) => unknown;

export const ROOT = resolve(import.meta.dir, "../..");
export const SHELL_TIMEOUT_MS = 30_000;
// Stubs only what reaches Docker: `dev_compose` answers the database-exists query.
export const SCRIPT = [
  "set -euo pipefail",
  'source "$1/deploy/local/bootstrap.sh"',
  "dev_fail() { printf '%s\\n' \"$*\" >&2; exit 1; }",
  "dev_infrastructure() { :; }",
  "dev_compose() { printf '%s' \"${EXISTING_DATABASE:-f}\"; }",
  "acceptance_environment",
  "",
].join("\n");
export const LOCAL_API = "http://127.0.0.1";
export const FIXTURE_WORKSPACE = "local-fixture";
export const SECRETS_PATH = `/v1/workspaces/${FIXTURE_WORKSPACE}/secrets`;
export const SECRET_BAG = z.strictObject({
  name: z.string(),
  kind: z.enum(["custom_secret", "provider_key", "custom_endpoint", "platform_key", "webhook_secret"]),
  data: z.record(z.string(), z.string()),
});
export const GITHUB_FIELDS = ["app_id", "app_slug", "client_id", "client_secret", "private_key_pem", "webhook_secret"];
export const GITHUB_NAMES = GITHUB_FIELDS.map((field) => `LOCAL_GITHUB_${field.toUpperCase()}`);
export const LINEAR_FIELDS = ["client_id", "client_secret"];
export const LINEAR_NAMES = LINEAR_FIELDS.map((field) => `LOCAL_LINEAR_${field.toUpperCase()}`);
export const SLACK_FIELDS = ["client_id", "client_secret", "signing_secret"];
export const SLACK_NAMES = SLACK_FIELDS.map((field) => `LOCAL_SLACK_${field.toUpperCase()}`);
export const APP_NAMES = [...GITHUB_NAMES, ...LINEAR_NAMES, ...SLACK_NAMES];
export const CONNECTOR_ENV = [...APP_NAMES, "ACCEPTANCE_LOCAL_CONNECTOR_VAULT", "TYPESAFE_API_KEY"];
export const BOOTSTRAP_ENV = [...CONNECTOR_ENV, "NEXT_PUBLIC_API_URL", "LOCAL_ACCEPTANCE_API", "LOCAL_ACCEPTANCE_NAMESPACE",
  "CLERK_SECRET_KEY", "CLERK_WEBHOOK_SECRET", "ANTHROPIC_API_KEY", "PARALLEL_API_KEY", "EXA_API_KEY", "AGENTSFLEET_PG_HOST_PORT", "PATH"];
export const DECISION_ID = "01900000-0000-7000-8000-0000000000d1";
export const MODELS_PATH = "/v1/admin/models";
export const PLATFORM_KEYS_PATH = "/v1/admin/platform-keys";

export let root = "";
let savedEnv: Record<string, string | undefined> = {};

/** The bootstrap's request is generic over its reply; each fake answers with the shape its route returns. */
export function fakeRequest(handler: Handler): BootstrapRequest {
  return async <T>(method: string, path: string, body?: unknown): Promise<T> => (await handler(method, path, body)) as T;
}

/** `typeof fetch` also carries `preconnect`, which no code under test calls. */
export function fakeFetch(handler: (url: string | URL | Request, init?: RequestInit) => Promise<Response>): typeof fetch {
  return Object.assign(handler, { preconnect: globalThis.fetch.preconnect });
}

/** Registers the per-test temp directory and environment restore on the calling test file. */
export function installHooks(): void {
  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "acceptance-bootstrap-"));
    savedEnv = Object.fromEntries(BOOTSTRAP_ENV.map((name) => [name, process.env[name]]));
  });

  afterEach(async () => {
    mock.restore();
    for (const [name, value] of Object.entries(savedEnv)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
    await rm(root, { recursive: true, force: true });
  });
}
