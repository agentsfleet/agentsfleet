"use client";

import dynamic from "next/dynamic";
import type { RepositoryDirectoryProps } from "./RepositoryDirectoryDialog";
import type { ConfigureBranchesProps } from "./ConfigureBranchesDialog";

const Directory = dynamic(() => import("./RepositoryDirectoryDialog").then(module => module.RepositoryDirectoryDialog));
const Branches = dynamic(() => import("./ConfigureBranchesDialog").then(module => module.ConfigureBranchesDialog));

export function RepositoryDirectoryDialog(props: RepositoryDirectoryProps) {
  return props.open ? <Directory {...props} /> : null;
}

export function ConfigureBranchesDialog(props: ConfigureBranchesProps) {
  return props.open ? <Branches {...props} /> : null;
}
