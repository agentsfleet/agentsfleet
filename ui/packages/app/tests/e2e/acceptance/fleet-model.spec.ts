import { expect, test } from "@playwright/test";
import { z } from "zod";
import { ModelsSchema, type WorkspaceModel } from "@/lib/api/workspace-models";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { clientFor } from "./fixtures/api-client";
import { FIXTURE_KEY } from "./fixtures/constants";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { withReplyPage } from "./fixtures/reply-page";

const MODELS = "/v1/tenants/me/models";
const PLATFORM_DEFAULT = "platform-default";
const ENTRY_ID = z.object({id: z.uuid()});
const ENTRY = ENTRY_ID.extend({workspace_id: z.uuid()});
const MESSAGE = "Keep my unsent question after the model changes";
const MODEL_LABEL = "Fleet model";

test("changing the fleet model is one change that keeps its unsent message and survives reload", async ({page}) => {
  await withRuntimeChoice(async choice => {
    await withReplyPage(page, "incident-routing", async ({workspaceId, fleetId}) => {
      const composer = page.getByLabel("Chat composer", {exact: true}).getByRole("textbox");
      await composer.fill(MESSAGE);
      const postedMessages: string[] = [];
      const fleetPatches: string[] = [];
      page.on("request", request => {
        const path = new URL(request.url()).pathname;
        if (request.method() === "POST" && path.endsWith("/messages")) postedMessages.push(request.url());
        if (request.method() === "PATCH" && path.endsWith(`/fleets/${fleetId}`)) fleetPatches.push(request.postData() ?? "");
      });
      await page.getByRole("combobox", {name: MODEL_LABEL}).click();
      await page.getByRole("option", {name: choice.label, exact: true}).and(page.locator('[data-state="unchecked"]')).first().click();
      await expect.poll(async () => (await readFleet(workspaceId, fleetId)).model_ref).toBe(choice.ref);
      await expect(page.getByRole("combobox", {name: MODEL_LABEL})).toContainText(choice.label);
      expect(fleetPatches.map(body => JSON.parse(body) as unknown)).toEqual([{model_ref: choice.ref}]);
      await expect(composer).toHaveValue(MESSAGE);
      expect(postedMessages).toEqual([]);
      await page.reload();
      await expect(page.getByRole("combobox", {name: MODEL_LABEL})).toContainText(choice.label);
    });
  });
});

async function readFleet(workspace: string, fleet: string) {
  return FleetDetailSchema.parse(await clientFor(FIXTURE_KEY.regular).get<unknown>(`/v1/workspaces/${workspace}/fleets/${fleet}`));
}

/** A dummy credential allows selection without sending any inference request. */
async function withRuntimeChoice(body: (choice: WorkspaceModel) => Promise<void>): Promise<void> {
  const client = clientFor(FIXTURE_KEY.regular);
  const workspace = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
  const modelPath = `/v1/workspaces/${workspace}/models`;
  const choices = ModelsSchema.parse(await client.get<unknown>(modelPath));
  const existing = choices.items.find(model => model.ref !== PLATFORM_DEFAULT && model.eligibility.runtime);
  if (existing) {await body(existing); return;}
  const platform = choices.items.find(model => model.ref === PLATFORM_DEFAULT && model.eligibility.runtime);
  if (!platform) throw new Error("No priced runtime model available for the fixture");
  const secret = `model-selection-${crypto.randomUUID()}`;
  const secrets = `/v1/workspaces/${workspace}/secrets`;
  await client.post(secrets, {name: secret, kind: "provider_key", data: {provider: platform.provider, api_key: crypto.randomUUID()}});
  let id: string | undefined;
  try {
    const created = await client.post<unknown>(MODELS, {workspace_id: workspace, model_id: platform.model, secret_ref: secret});
    id = ENTRY_ID.parse(created).id;
    expect(ENTRY.parse(created).workspace_id).toBe(workspace);
    const model = ModelsSchema.parse(await client.get<unknown>(modelPath)).items.find(item => item.ref === id);
    if (!model?.eligibility.runtime) throw new Error("Fixture model is not runtime eligible");
    await body(model);
  } finally {
    try {if (id) await client.delete(`${MODELS}/${id}`);}
    finally {await client.delete(`${secrets}/${secret}`);}
  }
}
