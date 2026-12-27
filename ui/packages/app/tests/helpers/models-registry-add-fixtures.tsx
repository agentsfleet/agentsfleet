import React from "react";
import { afterEach, beforeEach, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { LibraryModel } from "@/lib/api/model-library-types";
import type { Secret } from "@/lib/api/secrets";
import { SECRETS_LOAD, type SecretsLoad } from "@/app/(dashboard)/w/[workspaceId]/settings/models/components/secrets-load";

export const createModelEntryActionMock = vi.fn();
export const setProviderSelfManagedActionMock = vi.fn();
export const replaceSecretActionMock = vi.fn();
export const createSecretActionMock = vi.fn();
export const findRegisteredModelActionMock = vi.fn();
export const readModelActivationActionMock = vi.fn();
export const modelIdentity = {isLoaded: true, isSignedIn: true, userId: "model-owner" as string | null};
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => modelIdentity}));

vi.mock("@/app/(dashboard)/w/[workspaceId]/settings/models/actions", () => ({
  createModelEntryAction: createModelEntryActionMock,
  setProviderSelfManagedAction: setProviderSelfManagedActionMock,
  replaceSecretAction: replaceSecretActionMock,
  findRegisteredModelAction: findRegisteredModelActionMock,
  readModelActivationAction: readModelActivationActionMock,
}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/secrets/actions", () => ({
  createSecretAction: createSecretActionMock,
}));

// Model catalogue state the Provider/Model pickers read — empty by default
// (free-text provider fallback); tests populate it to exercise the
// catalogue-backed <Select> branch.
const { catalogueState: catalogueMock } = vi.hoisted(() => ({
  catalogueState: {
    models: [] as LibraryModel[],
    status: "ready" as const,
    preload: vi.fn(),
    preloadAdvanced: vi.fn(),
  },
}));
export const catalogueState = catalogueMock;
vi.mock("@/app/(dashboard)/w/[workspaceId]/settings/models/components/ModelCatalogueProvider", () => ({
  useModelCatalogue: () => catalogueMock,
  // These suites exercise form shape, not prefetch policy — that has its own
  // suite in model-catalogue-provider.test.tsx. Hover speculation is off so a
  // stray pointer event cannot perturb the call counts asserted below.
  maySpeculateOnHover: () => false,
}));

export const ANTHROPIC_SECRET: Secret = {
  kind: "provider_key",
  name: "anthropic-prod",
  provider: "anthropic",
  created_at: "2026-04-30T00:00:00Z",
};
export const FORM_MODEL = "claude-sonnet-5-5";
export const ROTATED_API_KEY = "sk-ant-rotated-key";

export async function renderDialog(secrets: Secret[] = [], secretsLoad: SecretsLoad = SECRETS_LOAD.ready) {
  const { AddModelEntryDialog } = await import(
    "../../app/(dashboard)/w/[workspaceId]/settings/models/components/AddModelEntryDialog"
  );
  const onCreated = vi.fn();
  const onSecretsChanged = vi.fn();
  const onSecretsNeeded = vi.fn();
  const props = { workspaceId: "ws_1", secrets, secretsLoad, onCreated, onSecretsChanged, onSecretsNeeded };
  const rendered = render(React.createElement(AddModelEntryDialog, props));
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: /create model/i }));
  await screen.findByRole("dialog");
  return { onCreated, onSecretsChanged, onSecretsNeeded, user, unmount: rendered.unmount,
    rerender: (patch: Partial<typeof props> = {}) => rendered.rerender(React.createElement(AddModelEntryDialog, {...props, ...patch})) };
}

/** Fill the form with an exact custom identifier when the catalogue is empty. */
export async function fillKnownForm(
  _user: ReturnType<typeof userEvent.setup>,
  dialog: HTMLElement,
  { name, provider = "anthropic", key }: { name: string; provider?: string; key: string },
) {
  fireEvent.change(within(dialog).getByLabelText(/^key name$/i), { target: { value: name } });
  fireEvent.change(within(dialog).getByLabelText(/^provider$/i), { target: { value: provider } });
  fireEvent.change(within(dialog).getByLabelText(/^model$/i), { target: { value: FORM_MODEL } });
  fireEvent.change(within(dialog).getByLabelText(/^api key$/i), { target: { value: key } });
}

beforeEach(() => {
  vi.clearAllMocks();
  Object.assign(modelIdentity, {isLoaded: true, isSignedIn: true, userId: "model-owner"});
  catalogueState.models = [];
  findRegisteredModelActionMock.mockResolvedValue({ok: true, data: null});
  readModelActivationActionMock.mockResolvedValue({ok: true, data: false});
  createSecretActionMock.mockResolvedValue({ ok: true, data: { name: "anthropic" } });
  replaceSecretActionMock.mockResolvedValue({ ok: true, data: { name: "anthropic-prod" } });
  createModelEntryActionMock.mockResolvedValue({ ok: true, data: { id: "e1", model_id: "claude-sonnet-5", secret_ref: "anthropic", created_at: "1970-01-01T00:00:00.001Z" } });
  setProviderSelfManagedActionMock.mockResolvedValue({
    ok: true,
    data: { mode: "self_managed", provider: "anthropic", model: "claude-sonnet-5", context_cap_tokens: 200000, secret_ref: "anthropic", platform_default_available: true },
  });
});
afterEach(() => {
  cleanup();
});

