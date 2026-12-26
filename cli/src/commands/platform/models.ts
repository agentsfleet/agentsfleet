import { Effect } from "effect";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";
import { ADMIN_MODELS_PATH, decodePlatform, invalidInput, platformInput, platformPath, platformQuery, platformRequest, platformResult, readPlatformFile } from "./common.ts";
import { PlatformModelCreateSchema, PlatformModelPageSchema, PlatformModelSchema, PlatformModelSettingsSchema, PlatformModelUpdatedSchema } from "./model-schema.ts";
import type { RunnerPaging } from "./runners.ts";
import { nextPageCommand } from "../../lib/next-page.ts";
import { readLimitedPages } from "../../lib/every-page.ts";

export const platformModelsList = Effect.fn("platform.models.list")(function* (options: RunnerPaging) {
  const response = yield* modelPage(options);
  const output = yield* Output;
  if (output.format === OUTPUT_FORMAT.json || !output.stdoutIsTty) return yield* output.printJson(response);
  yield* output.printEntityTable({id: {key: "id"}, name: {key: "name", label: "NAME"}, domain: [
    {key: "provider", label: "PROVIDER"}, {key: "model_id", label: "MODEL"},
  ], ageKey: null}, response.models.map(({id, provider, model_id, metadata}) => ({id, provider, model_id, name: metadata.display_name})));
  if (response.next_cursor) yield* output.info(`Next page: ${nextPageCommand("agentsfleet platform models list", {
    "--limit": options.limit === undefined ? undefined : String(options.limit), "--starting-after": response.next_cursor,
  })}`);
});

// Walks the catalogue until the row appears or the server reports no next
// page. A cursor already followed would replay the same pages forever, so a
// repeat fails the read; no page count does.
export const platformModelShow = Effect.fn("platform.models.show")(function* (id: string) {
  let startingAfter: string | undefined;
  const seen = new Set<string>();
  for (;;) {
    const response = yield* modelPage({startingAfter});
    const model = response.models.find((row) => row.id === id);
    if (model) return yield* platformResult(model, model.metadata.display_name, {
      ID: model.id, Provider: model.provider, Model: model.model_id,
      "Context tokens": String(model.metadata.context_cap_tokens), "Price periods": String(model.prices.length),
      "Verified at": model.metadata.context_verified_at,
    });
    if (response.next_cursor === null) return yield* Effect.fail(invalidInput("This model was not found in the platform catalogue"));
    if (seen.has(response.next_cursor)) return yield* Effect.fail(invalidInput("The platform catalogue could not be read completely"));
    seen.add(response.next_cursor); startingAfter = response.next_cursor;
  }
});

export const platformModelWrite = Effect.fn("platform.models.write")(function* (file: string, id?: string) {
  const input = yield* readPlatformFile(file);
  if (id === undefined) {
    const body = yield* platformInput(PlatformModelCreateSchema, input);
    const model = yield* decodePlatform(PlatformModelSchema, yield* platformRequest({path: ADMIN_MODELS_PATH, method: HTTP_METHOD.post, body}));
    yield* platformResult(model, "Model created", {ID: model.id, Provider: model.provider, Model: model.model_id});
  } else {
    const body = yield* platformInput(PlatformModelSettingsSchema, input);
    const model = yield* decodePlatform(PlatformModelUpdatedSchema, yield* platformRequest({path: platformPath(ADMIN_MODELS_PATH, id), method: HTTP_METHOD.patch, body}));
    yield* platformResult(model, "Model updated", {ID: model.id});
  }
});

export const platformModelDelete = Effect.fn("platform.models.delete")(function* (id: string) {
  yield* platformRequest({path: platformPath(ADMIN_MODELS_PATH, id), method: HTTP_METHOD.delete});
  yield* platformResult({id, deleted: true}, "Model deleted", {ID: id});
});

const modelPage = Effect.fn("platform.models.page")(function* (options: RunnerPaging) {
  return yield* readLimitedPages(
    "model",
    options.limit,
    options.startingAfter,
    (pageLimit, cursor) =>
      platformRequest({
        path: ADMIN_MODELS_PATH + platformQuery({ limit: pageLimit, starting_after: cursor }),
      }).pipe(Effect.flatMap((body) => decodePlatform(PlatformModelPageSchema, body))),
    "models",
  );
});
