import { describe, expect, it } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { listModelEntriesActionMock, listSecretsActionMock, createModelEntryActionMock, replaceSecretActionMock, createSecretActionMock, entry, registry, renderTable } from "./helpers/models-registry-fixtures";

const MODEL_ID = "claude-sonnet-5-5";
const SAVED = {kind: "provider_key", name: "anthropic", provider: "anthropic", created_at: "2026-04-30T00:00:00Z"};
type User = ReturnType<typeof userEvent.setup>;

async function open(user: User) {
  await user.click(screen.getByRole("button", {name: "Create model"}));
  const dialog = within(await screen.findByRole("dialog"));
  await dialog.findByLabelText("Key name");
  return dialog;
}

async function fill(_user: User, dialog: ReturnType<typeof within>) {
  fireEvent.change(dialog.getByLabelText("Provider"), {target: {value: "anthropic"}});
  fireEvent.change(dialog.getByLabelText("Model"), {target: {value: MODEL_ID}});
  fireEvent.change(dialog.getByLabelText("Key name"), {target: {value: SAVED.name}});
  fireEvent.change(dialog.getByLabelText("API key"), {target: {value: crypto.randomUUID()}});
}

function registration() {
  createSecretActionMock.mockResolvedValue({ok: true, data: {name: SAVED.name}});
  createModelEntryActionMock.mockResolvedValue({ok: true, data: entry({id: "e1", secret_ref: SAVED.name})});
  listModelEntriesActionMock.mockResolvedValue({ok: true, data: registry([entry({id: "e1", secret_ref: SAVED.name})])});
}

describe("Models registry stored secrets", () => {
  it("refreshes after storage and requires explicit reuse when the name already exists", async () => {
    registration();
    listSecretsActionMock.mockResolvedValueOnce({ok: true, data: {secrets: []}})
      .mockResolvedValue({ok: true, data: {secrets: [SAVED]}});
    await renderTable(registry([]));
    expect(listSecretsActionMock).not.toHaveBeenCalled();
    const user = userEvent.setup();
    const dialog = await open(user);
    await fill(user, dialog);
    await user.click(dialog.getByRole("button", {name: "Create model"}));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(listSecretsActionMock).toHaveBeenCalledWith("ws_1");

    const reopened = await open(user);
    await fill(user, reopened);
    expect(reopened.getByText(/That name is already in use/)).toBeTruthy();
    expect(reopened.getByRole("button", {name: "Create model"})).toHaveProperty("disabled", true);
    await user.click(reopened.getByRole("radio", {name: "Use saved key"}));
    await user.click(reopened.getByRole("combobox", {name: "Saved key"}));
    await user.click(screen.getByRole("option", {name: SAVED.name}));
    expect(reopened.queryByLabelText("API key")).toBeNull();
    await user.click(reopened.getByRole("button", {name: "Create model"}));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(createSecretActionMock).toHaveBeenCalledTimes(1);
    expect(createModelEntryActionMock).toHaveBeenCalledTimes(2);
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });

  it("retains saved-key metadata after a transient refresh failure without writing its value", async () => {
    registration();
    listSecretsActionMock.mockResolvedValueOnce({ok: true, data: {secrets: [SAVED]}})
      .mockResolvedValue({ok: false, error: "Temporarily unavailable", status: 503});
    await renderTable(registry([]));
    const user = userEvent.setup();
    const first = await open(user);
    await user.click(first.getByRole("button", {name: "Cancel"}));
    const reopened = await open(user);
    fireEvent.change(reopened.getByLabelText("Provider"), {target: {value: SAVED.provider}});
    fireEvent.change(reopened.getByLabelText("Model"), {target: {value: MODEL_ID}});
    await user.click(reopened.getByRole("radio", {name: "Use saved key"}));
    await user.click(reopened.getByRole("combobox", {name: "Saved key"}));
    await user.click(screen.getByRole("option", {name: SAVED.name}));
    await user.click(reopened.getByRole("button", {name: "Create model"}));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(createModelEntryActionMock).toHaveBeenCalledWith({workspace_id: "ws_1", model_id: MODEL_ID, secret_ref: SAVED.name});
    expect(createSecretActionMock).not.toHaveBeenCalled();
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });

  it.each(["refused", "rejected"])("recovers saved keys after a first %s secret read and keeps the form usable", async failure => {
    registration();
    if (failure === "rejected") listSecretsActionMock.mockRejectedValueOnce(new Error("Connection lost"));
    else listSecretsActionMock.mockResolvedValueOnce({ok: false, error: "Temporarily unavailable", status: 503});
    listSecretsActionMock.mockResolvedValue({ok: true, data: {secrets: []}});
    await renderTable(registry([]));
    expect(listSecretsActionMock).not.toHaveBeenCalled();
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(dialog.getByLabelText("API key")).toBeTruthy();
    await user.click(dialog.getByRole("radio", {name: "Use saved key"}));
    expect(await dialog.findByText(/Couldn’t load saved keys/)).toBeTruthy();
    expect(dialog.queryByLabelText("API key")).toBeNull();
    expect(dialog.getByRole("button", {name: "Create model"})).toHaveProperty("disabled", true);
    expect(createSecretActionMock).not.toHaveBeenCalled();
    await user.click(dialog.getByRole("button", {name: "Try again"}));
    await dialog.findByRole("combobox", {name: "Saved key"});
    await user.click(dialog.getByRole("radio", {name: "Add new key"}));
    await fill(user, dialog);
    await user.click(dialog.getByRole("button", {name: "Create model"}));
    await waitFor(() => expect(createSecretActionMock).toHaveBeenCalledTimes(1));
    expect(replaceSecretActionMock).not.toHaveBeenCalled();
  });
});
