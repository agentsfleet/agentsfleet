import type { SQL } from "bun";
import { openCatalogueDatabase } from "./database";

export const CATALOGUE_DATABASE_URL = Bun.env.TEST_CATALOGUE_DATABASE_URL;
const UNUSED_DATABASE_URL = "postgres://unused@127.0.0.1:1/unused";

export function openIntegrationDatabase(): SQL {
  return openCatalogueDatabase(CATALOGUE_DATABASE_URL ?? UNUSED_DATABASE_URL);
}
