import { z } from "zod";
import { Instant } from "@/lib/api/decode";

export const SAVE_ACTIVITY = {
  refused: "save_refused_for_size",
  resumed: "save_resumed",
} as const;

const saveAddress = {
  scope: z.enum(["turn", "task_base", "task_increment"]),
  durable_task_id: z.uuidv7().optional(),
};

function hasScopeOwner(event: {scope: string; durable_task_id?: string}): boolean {
  return (event.scope === "turn") === (event.durable_task_id === undefined);
}

export const SaveRefusal = z.object({
  kind: z.literal(SAVE_ACTIVITY.refused),
  ...saveAddress,
  new_bytes: z.number().int().nonnegative(),
  ceiling_bytes: z.number().int().positive(),
  first_refused_at: Instant,
}).refine(hasScopeOwner);

export const SaveResumed = z.object({
  kind: z.literal(SAVE_ACTIVITY.resumed),
  ...saveAddress,
}).refine(hasScopeOwner);

export type SaveRefusal = z.infer<typeof SaveRefusal>;
export type SaveNotice = {refusal: SaveRefusal; resumed: boolean};
export const SAVING_AGAIN = "Saving again";

const BYTES_PER_KIB = 1024;
const BYTE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
const sizes = new Intl.NumberFormat("en", {maximumFractionDigits: 2});

function displayBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= BYTES_PER_KIB && unit < BYTE_UNITS.length - 1) {
    value /= BYTES_PER_KIB;
    unit += 1;
  }
  return `${sizes.format(value)} ${BYTE_UNITS[unit]}`;
}

export function saveWarning(event: SaveRefusal, taskName?: string): string {
  const ceiling = displayBytes(event.ceiling_bytes);
  const newBytes = displayBytes(event.new_bytes);
  // A small excess can round to the same display value as the ceiling.
  const attempted = newBytes === ceiling ? `${sizes.format(event.new_bytes)} B` : newBytes;
  const owner = event.scope === "turn" ? "This fleet" : `Task “${taskName ?? event.durable_task_id}”`;
  return `${owner}'s latest changes (${attempted}) are larger than one save can hold (${ceiling}). It keeps working, but these changes won't survive a host failure until they shrink.`;
}
