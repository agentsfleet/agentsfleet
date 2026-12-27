import { z } from "zod";
import { Instant } from "./decode";

export const MemoryAccessSchema = z.object({read: z.boolean(), publish: z.boolean()});
export const MemoryEntrySchema = z.object({key: z.string(), content: z.string(), category: z.string(), updated_at: Instant,
  visibility: z.enum(["fleet", "workspace"]), writer_fleet_id: z.string()});
export const MemoryPageSchema = z.object({items: z.array(MemoryEntrySchema), total: z.number().int().nonnegative().nullable(), next_cursor: z.string().nullable()});
