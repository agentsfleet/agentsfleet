import type { ReactNode } from "react";
import { DialogDescription, DialogHeader, DialogTitle } from "./Dialog";

export function CreationHeader({title, icon, children}: {title: string; icon: ReactNode; children: ReactNode}) {
  return <DialogHeader className="gap-lg pb-3xl max-summary:pb-7">
    <DialogTitle>
      <span className="flex items-center gap-lg">
        <span aria-hidden="true" className="grid size-8 shrink-0 place-items-center rounded-md bg-pulse/10 text-pulse">{icon}</span>
        {title}
      </span>
    </DialogTitle>
    <DialogDescription>{children}</DialogDescription>
  </DialogHeader>;
}
