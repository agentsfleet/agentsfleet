import type { InviteSummary } from "@/lib/api/invites";
import type { createSecret, SecretListResponse } from "@/lib/api/secrets";
import type { createTenantModelEntry, TenantModelEntryPageResult } from "@/lib/api/tenant_model_entries";
import type { SavedToolCall, TurnDetail } from "@/lib/api/turns";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import { leftRunning } from "@/tests/helpers/background-process";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";
import { DURABLE_TASK_IDS, INSTANT, summary } from "@/tests/helpers/task-reads";
import { researchTurn } from "./web-research-data";

// Account and workspace administration happens outside the runner. Only public
// fields from these synthetic API receipts enter the operator's messages.
const savedSecret = {name: "release-check"} satisfies Awaited<ReturnType<typeof createSecret>>;
const host = "releases.example.test";
const providerKey = "review-model";
const vault = {secrets: [
  {...savedSecret, kind: "custom_secret", host, shape: "token", created_at: INSTANT},
  {name: providerKey, kind: "provider_key", provider: "openai", created_at: INSTANT},
]} satisfies SecretListResponse;
const model = {id: "019a42b0-0000-7000-8000-000000000321", model_id: "gpt-4.1",
  secret_ref: providerKey, created_at: INSTANT} satisfies Awaited<ReturnType<typeof createTenantModelEntry>>;
const catalogue = {models: [{...model, workspace_id: WORKSPACE, provider: "openai", kind: "provider_key", has_key: true, active: false}],
  total: 1, next_cursor: null, platform_default_available: false} satisfies TenantModelEntryPageResult;
export const invitation = {id: "019a42b0-0000-7000-8000-000000000322", email: "reviewer@example.test", role: "member",
  link: "https://example.test/invitations/fixture-only", email_sent_at: INSTANT, email_status: "sent",
  created_at: INSTANT, expires_at: "2026-11-10T10:00:00Z"} satisfies InviteSummary;

export const taskRevision = (version: number) => ({
  ...summary(DURABLE_TASK_IDS[0], "running", version), title: `Verify the release callback · revision ${version}`,
});
export const turnId = (index: number) => "0199a801-1000-7000-8000-" + String(100 + index).padStart(12, "0");

function turn(index: number, message: string, response: string, ...calls: SavedToolCall[]): TurnDetail {
  const at = new Date(Date.UTC(2026, 10, 4, 3, 30 + index)).toISOString();
  return {...SCHEDULE_TURN, turn_id: turnId(index), fleet_id: FLEET_ID, workspace_id: WORKSPACE, event_type: "chat",
    actor: "steer:fixture-owner", created_at: at, updated_at: at, wall_ms: 3000,
    request_json: JSON.stringify({message}), response_text: response, tool_calls: calls.length ? {calls} : null};
}

function call(index: number, name: (typeof TOOL_NAME)[keyof typeof TOOL_NAME], args: SavedToolCall["arguments"], output: string): SavedToolCall {
  return {call_id: `1:${index}`, name, arguments: args, output_head: output, status: "succeeded", duration_ms: 240};
}

const task = taskRevision(1);
const command = "bun run verify-callback";
const search = researchTurn(SCHEDULE_TURN, false);

// Same native call names and receipts as the runner. No token, command, email
// or HTTP request leaves the browser fixture.
export const conversation: TurnDetail[] = [
  turn(1, `I added ${savedSecret.name} for ${host} in Secrets. How will it be used?`,
    `The workspace can sign requests to **${host}** without showing me the token.`),
  turn(2, `Secrets lists ${vault.secrets.map(secret => secret.name).join(" and ")}. Which belongs to the API?`,
    `| Secret | Purpose |\n| --- | --- |\n| ${savedSecret.name} | Release API |\n| ${providerKey} | Model provider |`),
  turn(3, "Verify the release using the saved sign-in.", "The authenticated check returned **24 passing tests**.",
    call(1, TOOL_NAME.REQUEST_ACCESS, {name: savedSecret.name}, `${savedSecret.name} is already available to this fleet, and this run holds it.`),
    call(2, TOOL_NAME.HTTP_REQUEST, {method: "GET", url: `https://${host}/checks`}, '{"passed":24,"failed":0}')),
  {...search, turn_id: turnId(4), created_at: "2026-11-04T03:34:00Z", updated_at: "2026-11-04T03:34:04Z"},
  {...turn(5, "Track the callback repair until the release checks pass.", "I started a task to verify the callback.",
    call(1, TOOL_NAME.TASK_START, {title: task.title, objective: "Verify the release callback", target: {kind: "api_only"},
      statements: [{id: "callback", question: "Did the callback pass?", yes: "The release check passed.", no: "The check failed."}]},
    `Started task ${task.id}. Its first run follows this one, and it is judged done against its statements; this run goes on as before.`)),
    durable_task_id: task.id, durable_task_title: task.title},
  turn(6, "Run the local verifier in the background and check its progress.", "The background verifier is running.",
    call(1, TOOL_NAME.RUN_COMMAND, {command_line: command, wait_ms_before_async: 100}, leftRunning(67)),
    call(2, TOOL_NAME.MANAGE_PROCESS, {action: "status", process_id: 67}, JSON.stringify({
      process_id: 67, status: "running", daemon: false, elapsed_ms: 900, command_line: command, output_tail: "Checking callback 2 of 3",
    }))),
  turn(7, `I added ${model.model_id} under Models. What changed?`, `**${model.model_id}** is now in the model catalogue.`),
  turn(8, `Models lists ${catalogue.total} custom model. Which one is it?`,
    catalogue.models.map(item => `- ${item.model_id} (${item.provider})`).join("\n")),
  turn(9, `I invited ${invitation.email} from Members. What happens next?`,
    "The invitation was sent. The reviewer can accept it to join the account."),
];
