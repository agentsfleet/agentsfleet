"use client";

// Per-viewer and workspace New fleet draft store. Separates message text, attachments,
// model override, and repository/branch choices by workspace so switching
// workspaces, reconnecting, or recovering from a failed create keeps each
// workspace's draft intact and clears it only on confirmed success.

import { z } from "zod";
import { EffortSchema, type Effort } from "@/lib/api/workspace-models";

export type DraftRepository = {
  readonly provider: "github";
  readonly repository: string;
  readonly base_branch: string | null;
};

export type NewFleetDraft = {
  readonly text: string;
  readonly files: readonly File[];
  readonly model: string | null;
  readonly effort?: {modelRef: string; level: Effort} | undefined;
  readonly repositories: readonly DraftRepository[];
};

const STORAGE_PREFIX = "af:new-fleet-draft:";

// A legacy workspace-only key has no verifiable owner. Never restore it.
export function draftKey(account: string, viewer: string, workspace: string) {
  return JSON.stringify([account, viewer, workspace]);
}

export const EMPTY_DRAFT: NewFleetDraft = Object.freeze({
  text: "",
  files: Object.freeze([]),
  model: null,
  repositories: Object.freeze([]),
});

const PersistedDraftSchema = z.object({
  text: z.string(),
  model: z.string().nullable(),
  effort: z.object({modelRef: z.string(), level: EffortSchema}).optional(),
  repositories: z.array(
    z.object({
      provider: z.literal("github"),
      repository: z.string().min(1),
      base_branch: z.string().nullable(),
    }),
  ),
});

type Listener = () => void;

export class NewFleetDraftStore {
  readonly #drafts = new Map<string, NewFleetDraft>();
  readonly #listeners = new Map<string, Set<Listener>>();

  read(workspace: string): NewFleetDraft {
    const cached = this.#drafts.get(workspace);
    if (cached) return cached;
    const restored = loadFromSession(workspace);
    if (restored) {
      this.#drafts.set(workspace, restored);
      return restored;
    }
    return EMPTY_DRAFT;
  }

  setText(workspace: string, text: string): void {
    const current = this.read(workspace);
    if (current.text === text) return;
    this.#write(workspace, { ...current, text });
  }

  setFiles(workspace: string, files: readonly File[]): void {
    const current = this.read(workspace);
    if (sameFileList(current.files, files)) return;
    this.#write(workspace, { ...current, files: [...files] });
  }

  setModel(workspace: string, model: string | null): void {
    const current = this.read(workspace);
    if (current.model === model) return;
    this.#write(workspace, { ...current, model, effort: undefined });
  }

  setEffort(workspace: string, effort: NewFleetDraft["effort"]): void {
    this.#write(workspace, {...this.read(workspace), effort});
  }

  setRepositories(workspace: string, repositories: readonly DraftRepository[]): void {
    const current = this.read(workspace);
    this.#write(workspace, { ...current, repositories: [...repositories] });
  }

  clear(workspace: string): void {
    this.#drafts.delete(workspace);
    removeFromSession(workspace);
    this.#notify(workspace);
  }

  subscribe(workspace: string, listener: Listener): () => void {
    let set = this.#listeners.get(workspace);
    if (!set) {
      set = new Set();
      this.#listeners.set(workspace, set);
    }
    set.add(listener);
    return () => {
      set.delete(listener);
      if (set.size === 0) this.#listeners.delete(workspace);
    };
  }

  /** Clears all in-memory and sessionStorage drafts (used in unit tests). */
  reset(): void {
    const keys = [...this.#drafts.keys(), ...this.#listeners.keys()];
    this.#drafts.clear();
    for (const key of keys) removeFromSession(key);
    for (const key of new Set(keys)) this.#notify(key);
  }

  #write(workspace: string, next: NewFleetDraft): void {
    const isEmpty =
      next.text.length === 0 &&
      next.files.length === 0 &&
      next.model === null &&
      next.effort === undefined &&
      next.repositories.length === 0;
    if (isEmpty) {
      this.#drafts.delete(workspace);
      removeFromSession(workspace);
    } else {
      this.#drafts.set(workspace, next);
      saveToSession(workspace, next);
    }
    this.#notify(workspace);
  }

  #notify(workspace: string): void {
    const set = this.#listeners.get(workspace);
    if (!set) return;
    for (const listener of set) listener();
  }
}

export const newFleetDrafts = new NewFleetDraftStore();

function loadFromSession(workspace: string): NewFleetDraft | null {
  try {
    if (typeof window === "undefined") return null;
    const raw = window.sessionStorage.getItem(`${STORAGE_PREFIX}${workspace}`);
    if (!raw) return null;
    const parsed = PersistedDraftSchema.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    return {
      text: parsed.data.text,
      files: [],
      model: parsed.data.model,
      ...parsed.data.effort ? {effort: parsed.data.effort} : {},
      repositories: parsed.data.repositories,
    };
  } catch {
    return null;
  }
}

function saveToSession(workspace: string, draft: NewFleetDraft): void {
  try {
    if (typeof window === "undefined") return;
    window.sessionStorage.setItem(
      `${STORAGE_PREFIX}${workspace}`,
      JSON.stringify({
        text: draft.text,
        model: draft.model,
        effort: draft.effort,
        repositories: draft.repositories,
      }),
    );
  } catch {
    // Storage quota or private browsing restrictions fall back to memory-only drafts.
  }
}

function removeFromSession(workspace: string): void {
  try {
    if (typeof window === "undefined") return;
    window.sessionStorage.removeItem(`${STORAGE_PREFIX}${workspace}`);
  } catch {
    // Ignore storage removal errors.
  }
}

function sameFileList(a: readonly File[], b: readonly File[]): boolean {
  if (a.length !== b.length) return false;
  return (
    JSON.stringify(a.map((file) => [file.name, file.size, file.lastModified])) ===
    JSON.stringify(b.map((file) => [file.name, file.size, file.lastModified]))
  );
}
