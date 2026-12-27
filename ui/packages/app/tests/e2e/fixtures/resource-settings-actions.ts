import {visualMembers, visualInvites, visualModels, visualCatalogueModel, visualParity, VISUAL_VIEWER_ID} from "./visual-fixture-data";
import type {ActionResult} from "@/lib/actions/with-token";
import type {MemberSummary} from "@/lib/api/tenant-members";
import type {InviteSummary} from "@/lib/api/invites";
import type {Secret} from "@/lib/api/secrets";
import type {TenantModelEntryPageResult} from "@/lib/api/tenant_model_entries";
import type {ListApprovalsOpts} from "@/lib/api/approvals";
import type {ApprovalIdentity, CheckedApproval} from "@/lib/api/approval-resolution";
import {getApproval, getApprovalStatus, listApprovals} from "@/lib/api/approvals";
import {ApiError} from "@/lib/api/errors";
import {CATALOGUE_MODEL} from "@/tests/helpers/catalogue-fixtures";
import {WORKSPACE, FLEET_ID} from "@/tests/helpers/fleet-fixtures";

const FIXTURE_TOKEN = "fixture-token";

export const SAMPLE_MEMBERS: MemberSummary[] = [
  {user_id: VISUAL_VIEWER_ID, display_name: "Kishore Neelamegam", email: "you@example.test", role: "owner", joined_at: "2026-11-01T10:00:00Z"},
  {user_id: "member", display_name: "Release reviewer", email: "reviewer@example.test", role: "member", joined_at: "2026-11-05T10:00:00Z"},
];
export const SAMPLE_INVITES: InviteSummary[] = [{id: "invite", email: "teammate@example.test", role: "member", created_at: "2026-11-11T10:00:00Z",
  expires_at: "2026-11-18T10:00:00Z", link: "https://example.test/invitation", email_status: "failed", email_sent_at: null}];
const SECRETS: Secret[] = [{kind: "provider_key", provider: CATALOGUE_MODEL.provider, name: "Fireworks workspace", created_at: "2026-11-11T10:00:00Z"}];
export const SAMPLE_MODELS: TenantModelEntryPageResult = {models: [{id: "model", model_id: CATALOGUE_MODEL.id,
  display_name: CATALOGUE_MODEL.display_name, workspace_id: WORKSPACE, secret_ref: SECRETS[0]?.name ?? "", provider: CATALOGUE_MODEL.provider,
  kind: "provider_key", active: true, has_key: true, context_cap_tokens: CATALOGUE_MODEL.context_cap_tokens, created_at: "2026-11-11T10:00:00Z"}],
  platform_default_available: true, platform_default: {context_cap_tokens: CATALOGUE_MODEL.context_cap_tokens, provider: "fireworks", model: CATALOGUE_MODEL.id, display_name: CATALOGUE_MODEL.display_name}, next_cursor: null, total: 1};

/** Visual reads have sample data; a fixture can never send a real mutation. */
export async function getModelLibraryAction() {
  if (new URLSearchParams(location.search).has("holdCatalogue")) await fetch("/fixture/catalogue");
  return {ok: true, data: {version: "sample", models: [visualCatalogueModel()], total: 1, next_cursor: null}};
}
export async function listSecretsAction() {return {ok: true, data: {secrets: visualParity() ? SECRETS.map(secret => ({...secret, name: "OpenAI workspace", provider: "openai"})) : SECRETS}};}
export async function listModelEntriesAction() {return {ok: true, data: visualModels(SAMPLE_MODELS)};}
export async function loadTeamAction() {return {ok: true, data: {members: visualMembers(SAMPLE_MEMBERS), invites: visualInvites(SAMPLE_INVITES)}};}
export async function listApprovalsAction(workspace: string, opts: ListApprovalsOpts = {}) {
  const query = new URLSearchParams(location.search);
  // `approvalRoute` sends the read through the real client, so a browser test answers it with `page.route`.
  if (query.has("approvalRoute")) {
    try {return {ok: true, data: await listApprovals(workspace, FIXTURE_TOKEN, opts)} as const;}
    catch (error) {return {ok: false, status: error instanceof ApiError ? error.status : 503, error: "Approvals unavailable"} as const;}
  }
  const items = query.has("taskProgress")
    ? [{gate_id: "task-question-1", workspace_id: WORKSPACE, fleet_id: FLEET_ID, gate_type: "question",
        status: "pending", proposed_action: "Should lint-fixer upgrade eslint to v9 or pin v8?",
        tool_name: "ask_user", action_name: "ask", blast_radius: ""}]
    : query.get("state") === "completed" ? [{gate_id: "sample-release-approval", workspace_id: WORKSPACE, fleet_id: FLEET_ID, gate_type: "destructive_action",
        status: "pending", proposed_action: "Publish runner image", tool_name: "registry", action_name: "publish", blast_radius: "Production registry · Release tag"}] : [];
  return {ok: true, data: {items, next_cursor: null}} as const;
}
async function refuse(): Promise<ActionResult<never>> {return {ok: false, status: 503, error: "Read-only component fixture. No changes were sent."};}
export async function readApprovalAction(workspaceId: string, gateId: string) {
  if (!new URLSearchParams(location.search).has("approvalRoute")) return refuse();
  return {ok: true, data: await getApproval(workspaceId, gateId, FIXTURE_TOKEN)};
}
export async function checkApprovalStatusAction(identity: ApprovalIdentity): Promise<ActionResult<CheckedApproval>> {
  if (!new URLSearchParams(location.search).has("approvalRoute")) return refuse();
  try {return {ok: true, data: await getApprovalStatus(identity, FIXTURE_TOKEN)};}
  catch (error) {return {ok: false, status: error instanceof ApiError ? error.status : 503, error: "Approval status unavailable"};}
}
export const resetProviderAction = refuse;
export const approveApprovalAction = refuse;
export const denyApprovalAction = refuse;
export const answerApprovalAction = refuse;
export const setProviderSelfManagedAction = refuse;
export const deleteModelEntryAction = refuse;
export const createModelEntryAction = refuse;
export const updateModelEntryAction = refuse;
export const findRegisteredModelAction = refuse;
export const readModelActivationAction = refuse;
export const replaceSecretAction = refuse;
export async function createSecretAction(workspace: string, body: {name: string; kind: string; data: Record<string, unknown>}) {
  if (workspace === WORKSPACE && new URLSearchParams(location.search).has("mockMcpToken") &&
    body.kind === "custom_secret" && Object.keys(body.data).join() === "token" && body.data.token === "fixture-only") {
    return {ok: true, data: {name: body.name}} as const;
  }
  return refuse();
}
export const removeMemberAction = refuse;
export const revokeInviteAction = refuse;
export const sendInviteEmailAction = refuse;
export const createInviteAction = refuse;
export const acceptInviteAction = refuse;
export const deleteSecretAction = refuse;
export const createApiKeyAction = refuse;
export const listApiKeysAction = refuse;
export const revokeApiKeyAction = refuse;
export const deleteApiKeyAction = refuse;
export async function disconnectAppAction(provider: string, workspace: string) {
  if (new URLSearchParams(location.search).has("hostedTransport")) {
    const response = await fetch(`/fixture/hosted/${workspace}/${provider}`, {method: "DELETE"});
    return response.json();
  }
  if (new URLSearchParams(location.search).has("disconnectRoute")) await fetch("/fixture/disconnect");
  return refuse();
}
