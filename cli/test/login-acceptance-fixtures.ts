// The values the login acceptance suite's server and client halves share.

export const IDENTITY = {
  user_id: "0193c5e1-0000-7000-8000-00000000abcd",
  email: "ada@example.com",
  display_name: "Ada Lovelace",
  tenant_id: "0193c5e0-0000-7000-8000-000000001234",
  tenant_name: "Ada's Workshop",
  credential: "session_token",
  scopes: ["fleet:read"],
} as const;

export const TEST_JWT = [
  Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
  Buffer.from(JSON.stringify({ sub: "user_acceptance", exp: 1_900_000_000 })).toString("base64url"),
  "acceptance_sig",
].join(".");
export const TEST_REFRESH_TOKEN = "rt_acceptance_fixture";

export interface Recorder {
  readonly stdout: string[];
  readonly stderr: string[];
  readonly events: Array<{ event: string; properties: Record<string, unknown> }>;
  savedToken: string | null;
  savedRefreshToken: string | null;
  saves: number;
  browserOpened: boolean;
  promptsAsked: number;
  cleared: boolean;
}

export const makeRecorder = (): Recorder => ({
  stdout: [],
  stderr: [],
  events: [],
  savedToken: null,
  savedRefreshToken: null,
  saves: 0,
  browserOpened: false,
  promptsAsked: 0,
  cleared: false,
});
