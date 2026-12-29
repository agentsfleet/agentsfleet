import { vi } from "vitest";

type MockClient = {
  init: ReturnType<typeof vi.fn>;
  capture: ReturnType<typeof vi.fn>;
  identify: ReturnType<typeof vi.fn>;
  reset?: ReturnType<typeof vi.fn>;
  group?: ReturnType<typeof vi.fn>;
  setPersonProperties?: ReturnType<typeof vi.fn>;
};

type LoadModuleOptions = {
  env?: Record<string, string | undefined>;
  pathname?: string;
  withWindow?: boolean;
  withIdleCallback?: boolean;
  client?: MockClient;
  windowObj?: object;
};

export function createWindow(pathname = "/workspaces") {
  return {
    location: { pathname },
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    localStorage: createLocalStorage(),
  };
}

export function clientWithGroups() {
  return {
    init: vi.fn(),
    capture: vi.fn(),
    identify: vi.fn(),
    reset: vi.fn(),
    group: vi.fn(),
    setPersonProperties: vi.fn(),
  };
}

export async function loadModule(options: LoadModuleOptions = {}) {
  vi.resetModules();

  const client = options.client ?? {
    init: vi.fn(),
    capture: vi.fn(),
    identify: vi.fn(),
  };

  vi.doMock("posthog-js/dist/module.slim", () => ({
    default: client,
  }));

  if (options.withWindow === false) {
    vi.unstubAllGlobals();
  } else {
    vi.stubGlobal("window", options.windowObj ?? createWindow(options.pathname));
    if (options.withIdleCallback !== false) {
      vi.stubGlobal(
        "requestIdleCallback",
        vi.fn((callback: () => void) => {
          callback();
          return 1;
        }),
      );
    } else {
      vi.stubGlobal("requestIdleCallback", undefined);
    }
  }

  vi.unstubAllEnvs();
  for (const key of ["NEXT_PUBLIC_POSTHOG_KEY", "NEXT_PUBLIC_POSTHOG_HOST"]) vi.stubEnv(key, undefined);
  for (const [key, value] of Object.entries(options.env ?? {})) {
    if (value === undefined) continue;
    vi.stubEnv(key, value);
  }

  const mod = await import("@/lib/analytics/posthog");
  return { mod, client };
}

export async function loadReadyModule(options: LoadModuleOptions = {}) {
  const result = await loadModule({
    ...options,
    env: { NEXT_PUBLIC_POSTHOG_KEY: "phc_live", ...options.env },
  });
  await result.mod.initAnalytics();
  return result;
}

export async function loadDeferredModule(options: {
  pathname?: string;
  windowObj?: object;
  client?: MockClient;
} = {}) {
  const client = options.client ?? clientWithGroups();
  let resolveImport!: (value: { default: MockClient }) => void;
  const importGate = new Promise<{ default: MockClient }>((resolve) => {
    resolveImport = resolve;
  });
  vi.resetModules();
  vi.doMock("posthog-js/dist/module.slim", () => importGate);
  vi.stubGlobal("window", options.windowObj ?? createWindow(options.pathname));
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
  const mod = await import("@/lib/analytics/posthog");
  const initPromise = mod.initAnalytics();
  return {
    mod,
    client,
    initPromise,
    finishImport: async () => {
      resolveImport({ default: client });
      await initPromise;
    },
  };
}

function createLocalStorage() {
  const store = new Map<string, string>();
  return {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, value),
    removeItem: (key: string) => void store.delete(key),
  };
}
