"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { liveRequest, requestErrorMessage } from "@/lib/api/live-request";
import { collectWorkspaceModels, ModelsSchema, type WorkspaceModel } from "@/lib/api/workspace-models";

const EMPTY: readonly WorkspaceModel[] = [];

export function useNewFleetModels(workspace: string) {
  const [models, setModels] = useState<WorkspaceModel[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef<AbortController | null>(null);

  useEffect(() => () => pending.current?.abort(), []);

  const open = useCallback(() => {
    if (models !== null || pending.current) return;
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
        pending.current = null;
        if (owner.signal.aborted) return;
        setModels(result.models);
        setError(result.error);
        setLoading(false);
      });
  }, [models, workspace]);

  return {models: models ?? EMPTY, loading, error, open};
}
