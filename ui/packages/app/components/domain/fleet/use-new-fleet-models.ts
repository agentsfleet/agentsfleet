"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { liveRequest, requestErrorMessage } from "@/lib/api/live-request";
import { collectWorkspaceModels, ModelsSchema, type WorkspaceModel } from "@/lib/api/workspace-models";

const EMPTY: readonly WorkspaceModel[] = [];

export function useNewFleetModels(workspace: string) {
  const [models, setModels] = useState<WorkspaceModel[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef<AbortController | null>(null);

  const load = useCallback(() => {
    if (pending.current) return;
    const owner = new AbortController();
    pending.current = owner;
    setLoading(true);
    setError(null);
    const path = `/live/v1/workspaces/${encodeURIComponent(workspace)}/models`;
    void collectWorkspaceModels(query => liveRequest({path: `${path}${query}`}, ModelsSchema, owner.signal))
      .then(
        items => ({models: items, error: null}),
        (failure: unknown) => ({models: null, error: requestErrorMessage(failure)}),
      )
      .then(result => {
        if (owner.signal.aborted) return;
        pending.current = null;
        setModels(result.models);
        setError(result.error);
        setLoading(false);
      });
  }, [workspace]);

  useEffect(() => {
    load();
    return () => {
      pending.current?.abort();
      pending.current = null;
    };
  }, [load]);

  const open = useCallback(() => {if (models === null) load();}, [load, models]);

  return {models: models ?? EMPTY, loading, error, open, refresh: load};
}
