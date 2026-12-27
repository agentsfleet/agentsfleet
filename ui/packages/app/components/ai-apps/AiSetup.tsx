"use client";

import type { ReactNode } from "react";
import { createContext, useContext, useEffect, useState, lazy, Suspense } from "react";

const Controls = lazy(() => import("./SetupControls"));
const Resource = createContext<string | null>(null);

export function AiSetupProvider({children}: {children: ReactNode}) {
  const [resource, setResource] = useState<string | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    void fetch("/api/ai-apps", {signal: controller.signal})
      .then(async response => (await import("@agentsfleet/design-system/ai-setup")).readResource(response))
      .then(setResource)
      .catch(() => setResource(null));
    return () => controller.abort();
  }, []);
  return <Resource value={resource}>{children}</Resource>;
}

export function AiSetup({collapsed, inline}: {collapsed?: boolean; inline?: boolean}) {
  const resource = useContext(Resource);
  if (!resource) return null;
  return <Suspense fallback={null}>
    <Controls resource={resource} collapsed={collapsed} inline={inline} />
  </Suspense>;
}
