"use client";

import Image from "next/image";
import { Button } from "@agentsfleet/design-system";
import { createContext, use, useCallback, useEffect, useMemo, useRef, useState, useTransition, type ReactNode } from "react";
import { artifactPath, ArtifactSchema, type Artifact } from "@/lib/api/turn-download";
import { readTurnDetailRoute } from "@/lib/streaming/fleet-stream-detail-reader";
import { retryDelayMs } from "@/lib/streaming/fleet-stream-reconnect";
import { FileIcon } from "@/components/domain/conversation/composer/UploadAttachments";
import { useFleetScope } from "@/components/domain/conversation/stream/FleetScope";

type Bindings = Map<string, Artifact>;
type Change = (file: Artifact, action: "cancel" | "retry" | "check") => void;
const Files = createContext<{turnId: string; byPath: Bindings; change: Change} | null>(null);

const EMPTY: Bindings = new Map();
/** How long a new link has to settle before its status is read. */
const FIRST_CHECK_DELAY_MS = 1_000;

function bindings(files: unknown) {
  if (!Array.isArray(files) || !files.length) return EMPTY;
  const byPath: Bindings = new Map();
  for (const item of files) {
    const parsed = ArtifactSchema.safeParse(item);
    if (parsed.success) byPath.set(parsed.data.reference, parsed.data);
  }
  return byPath;
}

type Props = {turnId: string; files: unknown; children: ReactNode};

export function ReplyFiles(props: Props) {
  const scope = useFleetScope();
  return <TurnFiles key={scope?.workspaceId + "/" + scope?.fleetId + "/" + props.turnId} {...props} />;
}

// One abortable read for the whole answer. Neither file actions nor status
// reads enter the serial Server Action queue used by other parts of the app.
function TurnFiles({turnId, files, children}: Props) {
  const scope = useFleetScope();
  const original = useMemo(() => bindings(files), [files]);
  const [snapshot, update] = useState<{source: Bindings; data: Bindings; check?: boolean}>();
  const current = snapshot?.source === original ? snapshot : undefined;
  const byPath = current?.data ?? original;
  useEffect(() => {
    if (!scope || !byPath.size || (!current?.check && !Array.from(byPath.values()).some(file =>
      file.progress?.state === "uploading" || file.progress?.state === "preparing"))) return;
    return startArtifactStatusPoll(scope.workspaceId, scope.fleetId, turnId, data => update({source: original, data}));
  }, [scope, turnId, byPath, current, original]);
  const value = useMemo(() => {
    const change: Change = (file, action) => update(previous => {
      const data = previous?.source === original ? previous.data : original;
      if (action === "check") return {source:original, data, check:true};
      const next = new Map(data);
      next.set(file.reference, {...file, progress: {state: action === "cancel" ? "cancelled" : "uploading",
        received_bytes: file.progress?.received_bytes ?? 0}});
      return {source:original, data:next};
    });
    return byPath.size ? {turnId, byPath, change} : null;
  }, [turnId, original, byPath]);
  return <Files value={value}>{children}</Files>;
}

/** Gives each request its signal. It aborts when the next request starts or the file leaves the page. */
function useRequestSignal(): () => AbortSignal {
  const owner = useRef<AbortController>(undefined);
  useEffect(() => () => owner.current?.abort(), []);
  return useCallback(() => {
    owner.current?.abort();
    owner.current = new AbortController();
    return owner.current.signal;
  }, []);
}

type PendingProps = {file: Artifact; name: string; path: string; change: Change; nextSignal: () => AbortSignal};

function Pending({file, name, path, change, nextSignal}: PendingProps) {
  const scope = useFleetScope();
  const [busy, start] = useTransition();
  const [failure, setFailure] = useState<"rejected" | "uncertain" | null>(null);
  const state = file.progress?.state;
  const interrupted = state === "interrupted";
  const action = interrupted ? "retry" : "cancel";
  const label = interrupted ? "Retry" : "Cancel";
  const status = state === "cancelled" ? "Cancelled" : state === "expired" ? "Expired. Ask for a new copy." :
    interrupted ? "Interrupted" : file.progress?.received_bytes && file.size_bytes ?
      Math.min(99, Math.floor(file.progress.received_bytes * 100 / file.size_bytes)) + "%" : "Preparing…";
  function submit() {
    start(async () => {
      const signal = nextSignal();
      try {
        const res = await fetch("/live" + path, {method: "PATCH", headers: {"Content-Type": "application/json"},
          body: JSON.stringify(action), redirect: "error", signal});
        setFailure(res.ok ? null : res.status < 500 && res.status !== 408 && res.status !== 429 ? "rejected" : "uncertain");
        change(file, res.ok ? action : "check");
      } catch {
        if (signal.aborted) return;
        setFailure("uncertain"); change(file, "check");
      }
    });
  }
  return <span className="upload-chip"><FileIcon name={name} /><bdi className="min-w-0 wrap-anywhere">{name}</bdi>
    <span className={`text-label ${failure === "rejected" ? "text-fleet-failure" : failure || interrupted ? "text-attention" : "text-muted-foreground"}`}>
      {failure === "rejected" ? "Request failed" : failure === "uncertain" ? "Request unconfirmed" : status}
    </span>
    {!scope?.archived && state !== "cancelled" && state !== "expired" &&
      <button type="button" className="min-h-8 pointer-coarse:min-h-11 text-(--aurora)" disabled={busy}
        aria-label={label + " delivery of " + name} onClick={submit}>{label}</button>}
  </span>;
}

export function ReplyFile({href, children}: {href: string; children: ReactNode}) {
  const scope = useFleetScope();
  const saved = use(Files);
  const nextSignal = useRequestSignal();
  // Markdown percent-encodes non-ASCII filenames. Keep escaped separators inert.
  let reference: string;
  try {reference = decodeURI(href);} catch {return <span>{children}</span>;}
  const file = saved?.byPath.get(reference);
  const path = scope && saved && file ? artifactPath({...scope, turnId: saved.turnId, artifactId: file.id}) : null;
  const name = reference.split("/").at(-1);
  if (!path || !file || !name || !saved) return <span>{children}</span>;
  if (!file.available) return <Pending key={file.progress?.state} file={file} name={name} path={path} change={saved.change} nextSignal={nextSignal} />;
  const url = "/live" + path;
  const download = <a className="upload-chip" href={url} download aria-label={`Save as… ${name}`}>
    <FileIcon name={name} /><bdi className="min-w-0 wrap-anywhere">{name}</bdi>
    <span className="file-save" aria-hidden="true">Save as…</span>
  </a>;
  if (!/\.(png|jpe?g|webp)$/i.test(name)) return download;
  return <span className="inline-flex max-w-full flex-wrap items-center gap-x-md align-middle">
    {download}
    <ImagePreview key={url} name={name} url={url} />
  </span>;
}

// Only mount a saved image on request. The browser reads the same authenticated
// route as Save as, without sending private files through the image optimizer.
function ImagePreview({name, url}: {name: string; url: string}) {
  const [state, setState] = useState<"closed" | "loading" | "ready" | "failed">("closed");
  const open = state !== "closed";
  return <>
    <Button type="button" variant="link" size="sm" className="px-sm pointer-coarse:min-h-11"
      aria-expanded={open} aria-label={`${open ? "Hide preview of" : "Preview"} ${name}`}
      onClick={() => setState(open ? "closed" : "loading")}>
      {open ? "Hide preview" : "Preview"}
    </Button>
    {open && <span className="my-sm block w-full basis-full">
      {state === "ready" ? null : <output data-chat-loading={state === "loading"} className="text-label text-muted-foreground">
        {state === "loading" ? "Loading preview…" : "Preview unavailable. Try downloading the file."}
      </output>}
      {state !== "failed" && <Image unoptimized loading="eager" src={url} alt={name} decoding="async" width={640} height={360} referrerPolicy="no-referrer"
        className="max-h-80 h-auto w-auto max-w-full rounded-md object-contain object-left"
        onLoad={() => setState("ready")} onError={() => setState("failed")} />}
    </span>}
  </>;
}

/** Polls pending artifact progress while visible and pauses timers while hidden. */
function startArtifactStatusPoll(
  workspaceId: string,
  fleetId: string,
  turnId: string,
  onUpdate: (data: Bindings) => void,
): () => void {
  const owner = new AbortController();
  let failedReads = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let inFlight = false;
  const clearTimer = () => { clearTimeout(timer); timer = undefined; };
  const schedule = (delayMs: number) => {
    clearTimer();
    if (document.visibilityState === "hidden") return;
    timer = setTimeout(() => { timer = undefined; void refresh(); }, delayMs);
  };
  async function refresh() {
    inFlight = true;
    let result: Awaited<ReturnType<typeof readTurnDetailRoute>>;
    try { result = await readTurnDetailRoute(workspaceId, fleetId, turnId, owner.signal); }
    finally { inFlight = false; }
    if (owner.signal.aborted) return;
    if (result.ok && result.data.turn_id === turnId) onUpdate(bindings(result.data.artifacts));
    else if (!result.ok && (result.status === 401 || result.status === 403 || result.status === 404)) onUpdate(EMPTY);
    else { failedReads += 1; schedule(retryDelayMs(failedReads)); }
  }
  const onVisibilityChange = () => {
    if (document.visibilityState === "hidden") clearTimer();
    else if (!inFlight && timer === undefined) void refresh();
  };
  document.addEventListener("visibilitychange", onVisibilityChange);
  schedule(FIRST_CHECK_DELAY_MS);
  return () => {
    owner.abort();
    clearTimer();
    document.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
