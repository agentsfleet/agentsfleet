"use client";

import type { CaptureResult } from "posthog-js";
import type { AnalyticsConfig } from "./config";
import type { EventName, EventProps } from "./events";
import type { AnalyticsProps, AnalyticsValue } from "./auth-privacy";
import type { AnalyticsIdentityReader } from "./identity-gate";
import { PUBLIC_ANALYTICS_CONFIG, resolveConfig } from "./config";
import { EVENT_PROP_KEYS } from "./events";
import {
  filterAuthenticationEvent,
  onAuthenticationRoute,
  POSTHOG_PRIVACY_OPTIONS,
  sanitizeOutgoingEvent,
  sanitizeProps,
} from "./auth-privacy";
import { AnalyticsIdentityGate } from "./identity-gate";

type PostHogLike = {
  capture: (event: string, properties?: Record<string, AnalyticsValue>) => void;
  identify?: (distinctId: string, properties?: Record<string, AnalyticsValue>) => void;
  group?: (groupType: string, groupKey: string, properties?: Record<string, AnalyticsValue>) => void;
  setPersonProperties?: (props: Record<string, AnalyticsValue>) => void;
  has_opted_out_capturing?: () => boolean;
  get_distinct_id?: () => string;
  reset?: () => void;
};

export type AnalyticsContext = {
  workspaceId?: string | null;
  workspaceCount?: number;
  plan?: string;
};

const EVENT_NAVIGATION_CLICKED = "navigation_clicked";
// not a limit: past it, events load while the page is still busy
const ANALYTICS_IDLE_TIMEOUT_MS = 1_500;
// Lets a signed-out mount detect a prior session without PostHog internals.
const IDENTIFIED_MARKER_KEY = "uz_analytics_identified";
// Subsequent PostHog events carry the active workspace group.
const GROUP_TYPE_WORKSPACE = "workspace";
// Distinct events queue in arrival order while the analytics client loads;
// the bound is this tab's memory, not a server rule, if loading stalls.
// limit: TE05
const MAX_PENDING_EVENTS = 20;

let analyticsEnabled = false;
// Distinguishes disabled config from a client that has not loaded yet.
let analyticsConfigured = false;
let posthogClient: PostHogLike | null = null;
let initialization: Promise<void> | null = null;
const identityGate = new AnalyticsIdentityGate(() => { pendingContext = null; pendingTurns = []; });
let identifiedUserId: string | null = null;
let identifiedEmail: string | null = null;
// Identity work that raced the PostHog client load.
let pendingIdentify: { id: string; email?: string | null } | null = null;
let pendingReset = false;
// The workspace currently bound as the PostHog group.
let groupedWorkspaceId: string | null = null;
// Group/person context that raced the PostHog client load.
let pendingContext: AnalyticsContext | null = null;
let pendingTurns: Array<{ event: string; payload: Record<string, AnalyticsValue> }> = [];

export async function initAnalytics(prepare?: AnalyticsIdentityReader): Promise<void> {
  identityGate.bind(prepare);
  if (onAuthenticationRoute() || typeof window === "undefined") return;
  if (posthogClient) { flushPending(); return; }
  if (initialization) return initialization;
  const cfg = PUBLIC_ANALYTICS_CONFIG;
  analyticsEnabled = cfg.enabled;
  if (!cfg.enabled || !cfg.key) return;
  analyticsConfigured = true;
  initialization = initializeClient(cfg).catch(() => {
    // A blocked SDK must not break navigation or disable an already loaded client.
    if (!posthogClient) analyticsEnabled = false;
  }).finally(() => { initialization = null; });
  return initialization;
}

export function identifyAnalyticsUser(user: { id: string; email?: string | null }): void {
  if (onAuthenticationRoute()) return;
  if (!analyticsEnabled) return;
  if (posthogClient === null) {
    // Preserve identity work until the SDK loads.
    pendingIdentify = user;
    return;
  }
  pendingIdentify = null;
  if (!posthogClient.identify) return;
  if (identifiedUserId === user.id) {
    // Clerk may resolve the primary address after the initial identify.
    if (user.email && user.email !== identifiedEmail) {
      posthogClient.setPersonProperties?.(sanitizeProps({email: user.email}));
    }
    identifiedEmail = user.email ?? null;
    return;
  }

  const properties = sanitizeProps({
    user_id: user.id,
    email: user.email ?? undefined,
  });

  posthogClient.identify(user.id, properties);
  identifiedUserId = user.id;
  identifiedEmail = user.email ?? null;
  withMarkerStore((store) => store.setItem(IDENTIFIED_MARKER_KEY, "1"));
}

// Bind the workspace group and person context after the SDK and current identity
// are ready. Disabled analytics is a no-op.
export function setAnalyticsContext(ctx: AnalyticsContext): void {
  if (!analyticsEnabled || onAuthenticationRoute() || !identityGate.queueIsCurrent()) return;
  if (posthogClient === null || !identityReady()) {
    pendingContext = { ...pendingContext, ...ctx };
    return;
  }
  applyAnalyticsContext(ctx);
}

// Detect identity from this page load or its persisted marker.
export function hasStaleAnalyticsIdentity(): boolean {
  if (identifiedUserId !== null) return true;
  return withMarkerStore((store) => store.getItem(IDENTIFIED_MARKER_KEY)) != null;
}

// Consume the marker only after reset succeeds, so failed resets remain retryable.
export function resetAnalyticsIdentity(): void {
  identifiedUserId = null;
  identifiedEmail = null;
  pendingIdentify = null;
  // Reset also clears groups, so the next session must bind its workspace.
  groupedWorkspaceId = null;
  pendingContext = null;
  // Drop any product events buffered against the prior session — they must not
  // stitch onto the next (anonymous or other) identity.
  pendingTurns = [];
  if (analyticsConfigured && posthogClient === null) {
    // posthog-js is still loading (or its import failed — the next load
    // retries): keep the marker and let initAnalytics complete the reset.
    pendingReset = true;
    return;
  }
  if (analyticsEnabled && posthogClient?.reset) {
    pendingReset = true;
    posthogClient.reset();
  }
  pendingReset = false;
  withMarkerStore((store) => store.removeItem(IDENTIFIED_MARKER_KEY));
}

// Runtime catalog allowlists prevent extra fields from escaping widened objects;
// sanitizeProps would discard legitimate event-specific keys. Mount-time events
// stay in a bounded queue until the SDK and current identity are ready.
export function captureProductEvent<E extends EventName>(
  event: E,
  props: EventProps[E],
  // Optional person-properties set atomically with the event via PostHog's
  // `$set` reserved key — lets a capture also update the identified person
  // (e.g. last_app_requested) without a separate identify call.
  options?: { setPersonProperties?: Record<string, AnalyticsValue> },
): void {
  if (!analyticsEnabled || typeof window === "undefined") return;
  try {
    const payload: Record<string, AnalyticsValue | Record<string, AnalyticsValue>> = {
      path: window.location.pathname,
    };
    const bag = props as Record<string, unknown>;
    for (const key of EVENT_PROP_KEYS[event]) {
      const value = bag[key];
      if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
        payload[key] = value;
      }
    }
    if (options?.setPersonProperties) payload.$set = options.setPersonProperties;
    const finalPayload = payload as Record<string, AnalyticsValue>;
    captureOrQueue(event, finalPayload);
  } catch {
    // Analytics must never break the product flow it instruments — several
    // call sites sit beside one-time secret reveals.
  }
}

// The setup alert needs an individual receipt. Apply the same identity and
// consent checks before each attempt, including after an account switch.
export function setupReportingState(subject: string): "pending" | "stop" | "identified" | "contactable" {
  if (!analyticsEnabled || onAuthenticationRoute() || posthogClient?.has_opted_out_capturing?.()) return "stop";
  if (!posthogClient || !identityGate.allowsEvents()) return "pending";
  if (identifiedUserId !== subject) return "stop";
  return identifiedEmail?.trim() ? "contactable" : "identified";
}

export function trackAppEvent(event: string, properties: Partial<AnalyticsProps> = {}): void {
  if (!analyticsEnabled || typeof window === "undefined") return;
  const payload = sanitizeProps({
    ...properties,
    path: properties.path ?? window.location.pathname,
  });
  captureOrQueue(event, payload);
}

export function trackNavigationClicked(properties: Omit<AnalyticsProps, "path">): void {
  trackAppEvent(EVENT_NAVIGATION_CLICKED, properties);
}

export const appAnalyticsInternals = {
  sanitizeProps,
  resolveConfig,
};

// localStorage can be absent or throw in locked-down privacy modes, so every
// marker operation is best-effort despite the non-null lib.dom type.
function withMarkerStore<T>(fn: (store: Storage) => T): T | null {
  if (typeof window === "undefined") return null;
  try {
    const store = (window as { localStorage?: Storage }).localStorage;
    return store ? fn(store) : null;
  } catch {
    return null;
  }
}

function waitForAnalyticsIdle(): Promise<void> {
  return new Promise((resolveIdle) => {
    const requestIdle = (
      globalThis as {
        requestIdleCallback?: (callback: () => void, options: { timeout: number }) => number;
      }
    ).requestIdleCallback;
    if (typeof requestIdle === "function") {
      requestIdle(resolveIdle, { timeout: ANALYTICS_IDLE_TIMEOUT_MS });
      return;
    }
    setTimeout(resolveIdle, ANALYTICS_IDLE_TIMEOUT_MS);
  });
}

function safeCapture(client: PostHogLike, event: string, payload: Record<string, AnalyticsValue>): void {
  try {
    client.capture(event, payload);
  } catch {
    // A failing analytics transport must never interrupt product navigation or mutations.
  }
}

function readPersistedDistinctId(): string | null {
  if (typeof posthogClient?.get_distinct_id !== "function") return null;
  try {
    const id: unknown = posthogClient.get_distinct_id();
    return typeof id === "string" && id.length > 0 ? id : null;
  } catch {
    return null;
  }
}

function resetClientOnly(client: PostHogLike): void {
  identifiedUserId = null;
  identifiedEmail = null;
  groupedWorkspaceId = null;
  if (client.reset) {
    pendingReset = true;
    client.reset();
  }
  pendingReset = false;
  withMarkerStore((store) => store.removeItem(IDENTIFIED_MARKER_KEY));
}

function captureOrQueue(event: string, payload: Record<string, AnalyticsValue>): void {
  if (filterAuthenticationEvent(payload) === null || !identityGate.queueIsCurrent()) return;
  if (posthogClient !== null && identityReady()) {
    safeCapture(posthogClient, event, payload);
    return;
  }
  if (pendingTurns.length < MAX_PENDING_EVENTS) pendingTurns.push({ event, payload });
}

// The committed bootstrap owns identity; unresolved or cancelled effects hold telemetry.
function identityReady(): boolean {
  return identityGate.prepare((identity) => {
    const priorId = identifiedUserId ?? pendingIdentify?.id;
    const persistedId = readPersistedDistinctId();
    const staleDifferentUser =
      identity !== null
      && identifiedUserId === null
      && persistedId !== null
      && persistedId !== identity.id
      && hasStaleAnalyticsIdentity();
    if (pendingReset || (priorId && priorId !== identity?.id)) resetAnalyticsIdentity();
    else if (staleDifferentUser && posthogClient) resetClientOnly(posthogClient);
    pendingIdentify = null;
    if (identity) identifyAnalyticsUser(identity);
    else if (hasStaleAnalyticsIdentity()) resetAnalyticsIdentity();
  });
}

async function initializeClient(cfg: AnalyticsConfig): Promise<void> {
  await waitForAnalyticsIdle();
  if (onAuthenticationRoute() || !identityGate.ready()) return;
  const loaded = await import("./analytics-client");
  if (onAuthenticationRoute() || !identityGate.ready()) return;
  const posthog = loaded.default;
  posthog.init(cfg.key, {
    ...POSTHOG_PRIVACY_OPTIONS,
    extensionClasses: loaded.AnalyticsExtensions,
    before_send: (event: CaptureResult | null) => identityGate.allowsEvents() ? sanitizeOutgoingEvent(event) : null,
    // PostHog invokes loaded before enabling its queue or capturing the initial pageview.
    loaded: (client: PostHogLike) => { posthogClient = client; flushPending(); },
    api_host: cfg.host,
    person_profiles: "identified_only",
    autocapture: true,
    capture_pageview: true,
    capture_pageleave: true,
  });
  posthogClient = posthog;
  flushPending();
}

function flushPending(): void {
  if (!posthogClient || !identityGate.queueIsCurrent() || !identityReady()) return;
  // Newer queued identity survives an older sign-out reset.
  const queuedIdentify = pendingIdentify;
  pendingIdentify = null;
  if (pendingReset) resetAnalyticsIdentity();
  if (queuedIdentify !== null) identifyAnalyticsUser(queuedIdentify);
  // Person context must follow identity.
  const queuedContext = pendingContext;
  pendingContext = null;
  if (queuedContext !== null) setAnalyticsContext(queuedContext);
  // Reset discards events from the prior session; remaining events follow context.
  const queuedTurns = pendingTurns;
  pendingTurns = [];
  for (const queued of queuedTurns) safeCapture(posthogClient, queued.event, queued.payload);
}

function applyAnalyticsContext(ctx: AnalyticsContext): void {
  if (ctx.workspaceId && groupedWorkspaceId !== ctx.workspaceId && posthogClient?.group) {
    posthogClient.group(GROUP_TYPE_WORKSPACE, ctx.workspaceId);
    groupedWorkspaceId = ctx.workspaceId;
  }
  const personProps = sanitizeProps({ workspace_count: ctx.workspaceCount, workspace_plan: ctx.plan });
  if (Object.keys(personProps).length > 0 && posthogClient?.setPersonProperties) {
    posthogClient.setPersonProperties(personProps);
  }
}
