import type { AuthContext } from "./native-api.ts";
import type { RunResult } from "./cli.js";
import assert from "node:assert/strict";
import { Schema } from "effect";
import { tenantModelsRequest } from "./native-api.ts";
import { isValidId } from "@src/lib/id";
import { refusalCode } from "./negatives.ts";

const Catalogue = Schema.Struct({ models: Schema.Array(Schema.Struct({
  id: Schema.NonEmptyString, provider: Schema.NonEmptyString,
})) });
const StoredEntry = Schema.Struct({
  id: Schema.String.check(Schema.makeFilter(isValidId)), secret_ref: Schema.String, workspace_id: Schema.String, model_id: Schema.String,
});

const RegistryPage = Schema.Struct({
  models: Schema.Array(Schema.Struct({ ...StoredEntry.fields, workspace_id: Schema.optionalKey(Schema.String) })),
  next_cursor: Schema.NullOr(Schema.NonEmptyString),
});

export async function probeModel(run: (args: string[]) => Promise<RunResult>): Promise<string> {
  const listed = await run(["models", "list", "--provider", "anthropic", "--advanced", "--json"]);
  assert.equal(listed.code, 0, listed.stderr);
  const page = Schema.decodeUnknownSync(Catalogue)(JSON.parse(listed.stdout));
  const model = page.models.find((row) => row.provider === "anthropic");
  assert.ok(model, "the referenced-secret scenario needs a priced Anthropic model");
  return model.id;
}

// A committed POST can still return an unreadable reply. Only trust an ID
// when the whole reference matches a credential created by this run.
export async function removeOwnedEntry(context: AuthContext, secret: string, model: string): Promise<void> {
  const cursors = new Set<string>();
  let query = "";
  for (;;) {
    const page = Schema.decodeUnknownSync(RegistryPage)(await tenantModelsRequest(context, query, "GET"));
    const entry = page.models.find(row => row.workspace_id === context.workspaceId &&
      row.secret_ref === secret && row.model_id === model);
    if (entry) {
      await tenantModelsRequest(context, `/${entry.id}`, "DELETE");
      return;
    }
    if (page.next_cursor === null) return;
    assert.ok(!cursors.has(page.next_cursor), "model registry repeated a cursor");
    cursors.add(page.next_cursor);
    query = "?starting_after=" + encodeURIComponent(page.next_cursor);
  }
}

// The foreign key protects every registered credential. Never activate a
// dummy key for the tenant just to exercise this constraint.
export async function assertReferencedSecretProtected(
  context: AuthContext, secret: string, model: string, remove: () => Promise<RunResult>,
): Promise<void> {
  const reference = { workspace_id: context.workspaceId, secret_ref: secret, model_id: model };
  let ownedId: string | undefined;
  try {
    const { id, ...stored } = Schema.decodeUnknownSync(StoredEntry)(
      await tenantModelsRequest(context, "", "POST", reference),
    );
    assert.deepEqual(stored, reference, "registered model did not match the requested reference");
    ownedId = id;
    assert.equal(refusalCode(await remove()), "UZ-VAULT-004");
  } finally {
    if (ownedId) await tenantModelsRequest(context, `/${ownedId}`, "DELETE");
    else await removeOwnedEntry(context, secret, model);
  }
}
