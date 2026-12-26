// Apart from `refusal.ts`, so a page that only words a refusal does not load the
// schema library.
import type { Refusal } from "./refusal";
import { z } from "zod";

/** Reads a refusal out of a response body nobody has checked yet. */
export const ProblemSchema = z.object({
  user_message: z.string().optional(),
  detail: z.string().optional(),
  title: z.string().optional(),
  error_code: z.string().optional(),
}) satisfies z.ZodType<Refusal>;
