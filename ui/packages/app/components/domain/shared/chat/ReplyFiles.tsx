"use client";

import { createContext, useContext, useMemo, type ReactNode } from "react";
import { artifactPath, ArtifactSchema, type Artifact } from "@/lib/api/turn-download";
import { FileIcon } from "../../conversation/composer/UploadAttachments";
import { useFleetScope } from "../../conversation/stream/FleetScope";

const Files = createContext<{turnId: string; byPath: Map<string, Artifact>} | null>(null);

/** The rendered answer and its bindings are taken from the same saved turn. */
export function ReplyFiles({turnId, files, children}: {turnId: string; files: unknown; children: ReactNode}) {
  const value = useMemo(() => {
    if (!Array.isArray(files) || !files.length) return null;
    const byPath = new Map<string, Artifact>();
    for (const item of files) {
      const parsed = ArtifactSchema.safeParse(item);
      if (parsed.success) byPath.set(parsed.data.reference, parsed.data);
    }
    return {turnId, byPath};
  }, [files, turnId]);
  return <Files value={value}>{children}</Files>;
}

export function ReplyFile({href, children}: {href: string; children: ReactNode}) {
  const scope = useFleetScope();
  const saved = useContext(Files);
  // Markdown percent-encodes non-ASCII filenames. Keep escaped separators inert.
  let reference: string;
  try {reference = decodeURI(href);} catch {return <span>{children}</span>;}
  const file = saved?.byPath.get(reference);
  const path = scope && saved && file ? artifactPath({...scope, turnId: saved.turnId, artifactId: file.id}) : null;
  const name = reference.split("/").at(-1);
  if (!path || !file || !name) return <span>{children}</span>;
  return <a className="upload-chip" href={`/live${path}`} download aria-label={`${file.available ? "Save as…" : "Retry download"} ${name}`}>
    <FileIcon name={name} /><bdi className="min-w-0 wrap-anywhere">{name}</bdi>
    {file.available ? <span className="file-save" aria-hidden="true">Save as…</span>
      : <span className="text-label text-(--provider-amber)">Retry</span>}
  </a>;
}
