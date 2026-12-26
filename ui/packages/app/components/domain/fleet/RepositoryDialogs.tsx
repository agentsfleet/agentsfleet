"use client";

import dynamic from "next/dynamic";
import type { RepositoryDirectoryProps } from "./RepositoryDirectoryDialog";

const Directory = dynamic(() => import("./RepositoryDirectoryDialog").then(module => module.RepositoryDirectoryDialog));

export function RepositoryDirectoryDialog(props: RepositoryDirectoryProps) {
  return props.open ? <Directory {...props} /> : null;
}
