import { statements } from "../catalogue/database";
const sql = statements(import.meta.dir);
export const LOCK_VERSION = await sql("lock_version");
export const SELECT_ROWS = await sql("select_rows");
export const UPSERT_MODELS = await sql("upsert_models");
export const UPSERT_PRICES = await sql("upsert_prices");
export const DELETE_PRICES = await sql("delete_prices");
export const DELETE_MODELS = await sql("delete_models");
export const BUMP_VERSION = await sql("bump_version");
