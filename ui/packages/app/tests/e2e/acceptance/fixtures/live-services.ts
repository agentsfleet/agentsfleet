/**
 * live-services.ts — the external services a deployed stack is woken by, as a
 * journey reaches them: GitHub's REST API, Slack's Web API, Linear's GraphQL
 * API, Jira Cloud REST v3, and Zoho Desk REST v1.
 *
 * Nothing here stands in for any provider. The daemon drops what the platform
 * caused itself, so a journey acts on each provider as a person would; the
 * events that wake the fleet are the ones the providers send. A token is sent
 * only in its request's own header, and no failure here carries one.
 */
import { z } from "zod";

export type GithubMethod = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

export interface JiraClientConfig {
  readonly siteUrl: string;
  readonly email: string;
  readonly apiToken: string;
}

export interface ZohoClientConfig {
  readonly apiBase: string;
  readonly accessToken: string;
  readonly orgId: string;
}

const GITHUB_API = "https://api.github.com";
// https://docs.github.com/rest/about-the-rest-api/api-versions
const GITHUB_API_VERSION = "2022-11-28";
const SLACK_API = "https://slack.com/api";
const LINEAR_GRAPHQL_API = "https://api.linear.app/graphql";
export const DEFAULT_ZOHO_API_BASE = "https://desk.zoho.com";
// A generic client name: GitHub refuses a request with no User-Agent.
const USER_AGENT = "acceptance-journey";
const REQUEST_TIMEOUT_MS = 30_000;
const HTTP_NO_CONTENT = 204;
const GithubRefusal = z.object({message: z.string()});
const SlackAnswer = z.object({ok: z.boolean(), error: z.string().optional()});
const LinearAnswer = z.object({
  data: z.unknown().optional(),
  errors: z.array(z.object({message: z.string()})).optional(),
});

/**
 * The variables a journey cannot run without. Any that is unset fails the
 * journey in one sentence naming each; a value is never printed.
 */
export function requiredVariables<Name extends string>(names: readonly Name[]): Record<Name, string> {
  const missing = names.filter((name) => !process.env[name]);
  if (missing.length > 0) {
    throw new Error(`${missing.join(", ")} ${missing.length === 1 ? "is" : "are"} not set; this journey runs against a deployed stack and needs ${missing.length === 1 ? "it" : "each"}`);
  }
  return Object.fromEntries(names.map((name) => [name, process.env[name] ?? ""])) as Record<Name, string>;
}

/** One variable a journey cannot run without, as `requiredVariables` reads it. */
export function requiredVariable<Name extends string>(name: Name): string {
  return requiredVariables([name])[name];
}

/** One optional environment override with a deterministic default fallback. */
export function optionalVariable(name: string, fallback: string): string {
  const value = process.env[name]?.trim();
  return value && value.length > 0 ? value : fallback;
}

/**
 * One GitHub REST call as the account whose token this is: the parsed body,
 * or `null` for an answer with none. A refusal names GitHub's status and
 * message.
 */
export async function callGithub<T>(
  token: string, method: GithubMethod, path: string, schema: z.ZodType<T>, body?: Readonly<Record<string, unknown>>,
): Promise<T> {
  const response = await fetch(`${GITHUB_API}${path}`, {
    method, body: body === undefined ? undefined : JSON.stringify(body), redirect: "error", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    headers: {Accept: "application/vnd.github+json", Authorization: `Bearer ${token}`, "User-Agent": USER_AGENT, "X-GitHub-Api-Version": GITHUB_API_VERSION},
  });
  if (response.status === HTTP_NO_CONTENT) return schema.parse(null);
  const answer: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const refused = GithubRefusal.safeParse(answer);
    throw new Error(`GitHub answered ${response.status} to ${method} ${path}: ${refused.success ? refused.data.message : "no message"}`);
  }
  return schema.parse(answer);
}

/** One Slack Web API call as the person whose token this is. A refusal names Slack's reason and nothing else. */
export async function callSlack<T>(token: string, method: string, params: Readonly<Record<string, string>>, schema: z.ZodType<T>): Promise<T> {
  const response = await fetch(`${SLACK_API}/${method}`, {
    method: "POST", body: new URLSearchParams(params), signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    headers: {Authorization: `Bearer ${token}`},
  });
  if (!response.ok) throw new Error(`Slack answered ${response.status} for ${method}`);
  const body: unknown = await response.json();
  const answer = SlackAnswer.parse(body);
  if (!answer.ok) throw new Error(`Slack refused ${method}: ${answer.error ?? "no reason given"}`);
  return schema.parse(body);
}

/** One Linear GraphQL call as the test account whose API key this is. */
export async function callLinear<T>(
  apiKey: string, query: string, variables: Readonly<Record<string, unknown>>, schema: z.ZodType<T>,
): Promise<T> {
  const response = await fetch(LINEAR_GRAPHQL_API, {
    method: "POST", body: JSON.stringify({query, variables}), redirect: "error", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    headers: {Accept: "application/json", Authorization: apiKey, "Content-Type": "application/json", "User-Agent": USER_AGENT},
  });
  if (!response.ok) throw new Error(`Linear answered ${response.status}`);
  const parsed = LinearAnswer.parse(await response.json());
  if (parsed.errors && parsed.errors.length > 0) {
    throw new Error(`Linear GraphQL error: ${parsed.errors.map((err) => err.message).join("; ")}`);
  }
  return schema.parse(parsed.data);
}

/** One Jira Cloud REST v3 call using Basic authentication. */
export async function callJira<T>(
  config: JiraClientConfig, method: GithubMethod, path: string, schema: z.ZodType<T>, body?: Readonly<Record<string, unknown>>,
): Promise<T> {
  const base = config.siteUrl.replace(/\/+$/u, "");
  const basic = Buffer.from(`${config.email}:${config.apiToken}`).toString("base64");
  const response = await fetch(`${base}/rest/api/3${path}`, {
    method, body: body === undefined ? undefined : JSON.stringify(body), redirect: "error", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    headers: {Accept: "application/json", Authorization: `Basic ${basic}`, "Content-Type": "application/json", "User-Agent": USER_AGENT},
  });
  if (response.status === HTTP_NO_CONTENT) return schema.parse(null);
  const answer: unknown = await response.json().catch(() => null);
  if (!response.ok) throw new Error(`Jira answered ${response.status} to ${method} ${path}`);
  return schema.parse(answer);
}

/** One Zoho Desk REST v1 call scoped by `orgId`. */
export async function callZoho<T>(
  config: ZohoClientConfig, method: GithubMethod, path: string, schema: z.ZodType<T>, body?: Readonly<Record<string, unknown>>,
): Promise<T> {
  const base = config.apiBase.replace(/\/+$/u, "");
  const response = await fetch(`${base}/api/v1${path}`, {
    method, body: body === undefined ? undefined : JSON.stringify(body), redirect: "error", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    headers: {
      Accept: "application/json", Authorization: `Zoho-oauthtoken ${config.accessToken}`,
      "Content-Type": "application/json", orgId: config.orgId, "User-Agent": USER_AGENT,
    },
  });
  if (response.status === HTTP_NO_CONTENT) return schema.parse(null);
  const answer: unknown = await response.json().catch(() => null);
  if (!response.ok) throw new Error(`Zoho Desk answered ${response.status} to ${method} ${path}`);
  return schema.parse(answer);
}
