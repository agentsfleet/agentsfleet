import { describe, expect, it } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { updateModelEntryActionMock, replaceSecretActionMock, entry, registry, renderTable } from "./helpers/models-registry-fixtures";
import { clickRowAction, renderEditDialog, EDIT_MODEL } from "./helpers/models-registry-edit-fixtures";

async function submitEdit(
  user: ReturnType<typeof userEvent.setup>,
  dialog: HTMLElement,
  fields: { model?: string; baseUrl?: string; apiKey?: string },
) {
  if (fields.model !== undefined) {
    const input = within(dialog).getByLabelText(/^model$/i);
    await user.clear(input);
    if (fields.model) await user.type(input, fields.model);
  }
  if (fields.baseUrl !== undefined) {
    const input = within(dialog).getByLabelText(/base url/i);
    await user.clear(input);
    if (fields.baseUrl) await user.type(input, fields.baseUrl);
  }
  if (fields.apiKey !== undefined) {
    await user.type(within(dialog).getByLabelText(/api key/i), fields.apiKey);
  }
  await user.click(within(dialog).getByRole("button", { name: /^save$/i }));
}

describe("Row actions — Edit", () => {
  it("saves a model change via PATCH; entering a key also replaces the shared secret whole", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5" });
    updateModelEntryActionMock.mockResolvedValue({
      ok: true,
      data: { id: "e1", model_id: EDIT_MODEL, secret_ref: "anthropic-prod", created_at: "1970-01-01T00:00:00.001Z" },
    });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "anthropic-prod" } });
    await renderTable(registry([target]));

    const user = userEvent.setup();
    await clickRowAction(user, "claude-sonnet-5", "Edit model");
    const dialog = await screen.findByRole("dialog");
    await submitEdit(user, dialog, { model: EDIT_MODEL, apiKey: "sk-ant-rotated" });

    await waitFor(() => expect(updateModelEntryActionMock).toHaveBeenCalledWith("e1", { model_id: EDIT_MODEL }));
    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws_1", "anthropic-prod", {
        provider: "anthropic",
        api_key: "sk-ant-rotated",
      }),
    );
  });

  it("rotates the model's saved Staging key while the page is in Main", async () => {
    const target = entry({ id: "staged-entry", workspace_id: "ws-staging" });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: target.secret_ref } });
    await renderTable(registry([target]));
    const user = userEvent.setup();
    await clickRowAction(user, "claude-sonnet-5", "Edit model");
    const dialog = await screen.findByRole("dialog");
    await submitEdit(user, dialog, { apiKey: "rotated-staging-key" });

    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws-staging", target.secret_ref, {
        provider: "anthropic",
        api_key: "rotated-staging-key",
      }),
    );
    expect(replaceSecretActionMock).toHaveBeenCalledOnce();
  });

  it("changes only the model when no key is entered — replace is never called", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5" });
    updateModelEntryActionMock.mockResolvedValue({
      ok: true,
      data: { id: "e1", model_id: EDIT_MODEL, secret_ref: "anthropic-prod", created_at: "1970-01-01T00:00:00.001Z" },
    });
    const { dialog, onSaved, user } = await renderEditDialog(target);
    await submitEdit(user, dialog, { model: EDIT_MODEL });

    await waitFor(() => expect(updateModelEntryActionMock).toHaveBeenCalledWith("e1", { model_id: EDIT_MODEL }));
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
  });

  it("replaces only the secret when the model is unchanged — PATCH is never called", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5" });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "anthropic-prod" } });
    const { dialog, onSaved, user } = await renderEditDialog(target);
    await submitEdit(user, dialog, { apiKey: "sk-ant-rotated" });

    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws_1", "anthropic-prod", {
        provider: "anthropic",
        api_key: "sk-ant-rotated",
      }),
    );
    expect(updateModelEntryActionMock).not.toHaveBeenCalled();
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
  });

  it.each([
    {
      label: "refuses credential rotation when saved workspace is undefined",
      target: () => entry({ workspace_id: undefined }),
      fields: { apiKey: "sample-replacement-key" },
      setup: () => {},
      alertContains: "credential workspace is unavailable",
      expectUpdateCalled: false,
      expectReplaceCalled: false,
      expectCommitted: false,
    },
    {
      label: "refuses credential rotation when saved workspace mismatches form",
      target: () => entry({ workspace_id: "ws-staging" }),
      fields: { apiKey: "sample-replacement-key" },
      setup: () => {},
      alertContains: "credential workspace is unavailable",
      expectUpdateCalled: false,
      expectReplaceCalled: false,
      expectCommitted: false,
    },
    {
      label: "validation (non-https base URL) runs before either write",
      target: () =>
        entry({
          id: "e1",
          model_id: "claude-sonnet-5",
          kind: "custom_endpoint",
          provider: undefined,
          base_url: "https://api.example.com",
          has_key: true,
        }),
      fields: { baseUrl: "http://insecure.example.com" },
      setup: () => {},
      alertContains: null,
      expectUpdateCalled: false,
      expectReplaceCalled: false,
      expectCommitted: false,
    },
    {
      label: "keyed custom endpoint refuses a base-URL-only change that would drop the key",
      target: () =>
        entry({
          id: "e1",
          model_id: "vllm-model",
          secret_ref: "vllm-gateway",
          provider: "openai-compatible",
          kind: "custom_endpoint",
          base_url: "https://old.vllm.corp/v1",
          has_key: true,
        }),
      fields: { baseUrl: "https://new.vllm.corp/v1" },
      setup: () => {},
      alertContains: null,
      expectUpdateCalled: false,
      expectReplaceCalled: false,
      expectCommitted: false,
    },
    {
      label: "failed model write never reaches the credential — nothing is rotated",
      target: () => entry({ id: "e1", model_id: "claude-sonnet-5" }),
      fields: { model: EDIT_MODEL, apiKey: "sk-ant-rotated" },
      setup: () => {
        updateModelEntryActionMock.mockResolvedValue({
          ok: false,
          error: "conflict",
          errorCode: "UZ-MODELS-003",
        });
      },
      alertContains: null,
      expectUpdateCalled: true,
      expectReplaceCalled: false,
      expectCommitted: false,
    },
    {
      label: "failed replace alone surfaces alert without calling onCommitted",
      target: () => entry({ id: "e1", model_id: "claude-sonnet-5" }),
      fields: { apiKey: "sk-ant-rotated" },
      setup: () => {
        replaceSecretActionMock.mockResolvedValue({
          ok: false,
          error: "rejected",
          errorCode: "UZ-REQ-001",
        });
      },
      alertContains: null,
      expectUpdateCalled: false,
      expectReplaceCalled: true,
      expectCommitted: false,
    },
    {
      label: "failed replace after model PATCH strands only the model write and calls onCommitted",
      target: () => entry({ id: "e1", model_id: "claude-sonnet-5" }),
      fields: { model: EDIT_MODEL, apiKey: "sk-ant-rotated" },
      setup: () => {
        updateModelEntryActionMock.mockResolvedValue({
          ok: true,
          data: { id: "e1", model_id: EDIT_MODEL, secret_ref: "anthropic-prod", created_at: "1970-01-01T00:00:00.001Z" },
        });
        replaceSecretActionMock.mockResolvedValue({
          ok: false,
          error: "rejected",
          errorCode: "UZ-REQ-001",
        });
      },
      alertContains: null,
      expectUpdateCalled: true,
      expectReplaceCalled: true,
      expectCommitted: true,
    },
  ])(
    "validation, refusal & failure matrix: $label",
    async ({ target, fields, setup, alertContains, expectUpdateCalled, expectReplaceCalled, expectCommitted }) => {
      setup();
      const { dialog, onSaved, onCommitted, user } = await renderEditDialog(target());
      await submitEdit(user, dialog, fields);

      const alert = await within(dialog).findByRole("alert");
      if (alertContains) expect(alert.textContent).toContain(alertContains);
      if (expectUpdateCalled) expect(updateModelEntryActionMock).toHaveBeenCalledWith("e1", { model_id: EDIT_MODEL });
      else expect(updateModelEntryActionMock).not.toHaveBeenCalled();
      if (expectReplaceCalled) expect(replaceSecretActionMock).toHaveBeenCalled();
      else expect(replaceSecretActionMock).not.toHaveBeenCalled();
      if (expectCommitted) await waitFor(() => expect(onCommitted).toHaveBeenCalled());
      else expect(onCommitted).not.toHaveBeenCalled();
      expect(onSaved).not.toHaveBeenCalled();
    },
  );

  it("an opaque secret hides the key field and points at the CLI; model edits still work", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5", provider: undefined, kind: "custom_secret" });
    updateModelEntryActionMock.mockResolvedValue({
      ok: true,
      data: { id: "e1", model_id: "claude-opus-4-8", secret_ref: "anthropic-prod", created_at: "1970-01-01T00:00:00.001Z" },
    });
    const { dialog, onSaved, user } = await renderEditDialog(target);

    expect(within(dialog).queryByLabelText(/api key/i)).toBeNull();
    expect(within(dialog).getByText(/agentsfleet secrets update/i)).toBeTruthy();
    await submitEdit(user, dialog, { model: "claude-opus-4-8" });

    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });

  it("a custom endpoint edit replaces base URL and key together in one body", async () => {
    const target = entry({
      id: "e1",
      model_id: "vllm-model",
      secret_ref: "vllm-gateway",
      provider: "openai-compatible",
      kind: "custom_endpoint",
      base_url: "https://old.vllm.corp/v1",
    });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "vllm-gateway" } });
    const { dialog, onSaved, user } = await renderEditDialog(target);
    await submitEdit(user, dialog, { baseUrl: "https://new.vllm.corp/v1", apiKey: "sk-custom-new" });

    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws_1", "vllm-gateway", {
        provider: "openai-compatible",
        base_url: "https://new.vllm.corp/v1",
        api_key: "sk-custom-new",
      }),
    );
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
  });

  it("composes an empty provider fallback when a provider-key entry carries none", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5", provider: undefined });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "anthropic-prod" } });
    const { dialog, onSaved, user } = await renderEditDialog(target);
    await submitEdit(user, dialog, { apiKey: "sk-rotated" });

    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws_1", "anthropic-prod", {
        provider: "",
        api_key: "sk-rotated",
      }),
    );
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
  });

  it("a cleared model field disables Save — an empty model can never submit", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5", provider: undefined });
    const { dialog, user } = await renderEditDialog(target);

    const model = within(dialog).getByLabelText(/^model$/i) as HTMLInputElement;
    await user.clear(model);

    await waitFor(() =>
      expect((within(dialog).getByRole("button", { name: /^save$/i }) as HTMLButtonElement).disabled).toBe(true),
    );
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });

  it("a keyless custom endpoint requires a key before an endpoint change", async () => {
    const target = entry({
      id: "e1",
      model_id: "vllm-model",
      secret_ref: "vllm-gateway",
      provider: "openai-compatible",
      kind: "custom_endpoint",
      base_url: "https://old.vllm.corp/v1",
      has_key: false,
    });
    replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "vllm-gateway" } });
    const { dialog, onSaved, user } = await renderEditDialog(target);
    await submitEdit(user, dialog, { baseUrl: "https://new.vllm.corp/v1" });

    await waitFor(() => expect(within(dialog).getByRole("alert")).toBeTruthy());
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
    expect(onSaved).not.toHaveBeenCalled();

    await submitEdit(user, dialog, { apiKey: "gateway-fixture-key" });
    await waitFor(() =>
      expect(replaceSecretActionMock).toHaveBeenCalledWith("ws_1", "vllm-gateway", {
        provider: "openai-compatible",
        base_url: "https://new.vllm.corp/v1",
        api_key: "gateway-fixture-key",
      }),
    );
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
  });

  it("a missing credential prompts for a replacement key", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5", has_key: false });
    const { dialog } = await renderEditDialog(target);
    const key = within(dialog).getByLabelText(/api key/i) as HTMLInputElement;
    expect(key.placeholder).toBe("Enter replacement key");
  });

  it("a custom endpoint with no stored base URL renders the field empty", async () => {
    const target = entry({
      id: "e1",
      model_id: "vllm-model",
      secret_ref: "vllm-gateway",
      provider: "openai-compatible",
      kind: "custom_endpoint",
      base_url: undefined,
    });
    const { dialog } = await renderEditDialog(target);
    expect((within(dialog).getByLabelText(/base url/i) as HTMLInputElement).value).toBe("");
  });

  it("Cancel closes the dialog without saving", async () => {
    const target = entry({ id: "e1", model_id: "claude-sonnet-5" });
    const { dialog, onOpenChange, user } = await renderEditDialog(target);

    await user.click(within(dialog).getByRole("button", { name: /^cancel$/i }));

    expect(onOpenChange).toHaveBeenCalledWith(false);
    expect(updateModelEntryActionMock).not.toHaveBeenCalled();
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });
});
