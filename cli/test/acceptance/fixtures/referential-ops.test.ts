import { expect, mock, spyOn, test } from "bun:test";
import * as api from "./native-api.ts";
import { assertReferencedSecretProtected } from "./referential-ops.ts";

const context = { apiUrl: "https://invalid.example", workspaceId: "workspace", token: "session" };
const entry = {
  id: "0195b4ba-8d3a-7f13-8abc-000000000010", workspace_id: context.workspaceId,
  model_id: "model", secret_ref: "probe",
};
const refusal = (code: string) => ({
  code: 1, stderr: JSON.stringify({ error: { code, message: "refused" } }), stdout: "", durationMs: 0,
});

test("a mismatched model registration fails before attempting a delete", async () => {
  const wrong = { ...entry, id: "0195b4ba-8d3a-7f13-8abc-000000000011", secret_ref: "other" };
  const register = spyOn(api, "tenantModelsRequest")
    .mockResolvedValueOnce(wrong)
    .mockResolvedValueOnce({ models: [wrong], next_cursor: "more" })
    .mockResolvedValueOnce({ models: [entry], next_cursor: null })
    .mockResolvedValue(null);
  const remove = mock(async () => refusal("UZ-VAULT-004"));
  try {
    await expect(assertReferencedSecretProtected(context, "probe", "model", remove)).rejects.toThrow("registered model did not match the requested reference");
    expect(remove).not.toHaveBeenCalled();
    expect(register.mock.calls.slice(1)).toEqual([
      [context, "", "GET"], [context, "?starting_after=more", "GET"], [context, "/" + entry.id, "DELETE"],
    ]);
  } finally { register.mockRestore(); }
});

test("an unrelated refusal fails and the fixture unregisters exactly its own entry", async () => {
  const register = spyOn(api, "tenantModelsRequest").mockResolvedValueOnce(entry).mockResolvedValue(null);
  try {
    await expect(assertReferencedSecretProtected(context, "probe", "model", async () => refusal("UNAUTHORIZED")))
      .rejects.toThrow("UZ-VAULT-004");
    expect(register.mock.calls).toEqual([
      [context, "", "POST", { workspace_id: context.workspaceId, secret_ref: "probe", model_id: "model" }],
      [context, "/" + entry.id, "DELETE"],
    ]);
  } finally { register.mockRestore(); }
});
