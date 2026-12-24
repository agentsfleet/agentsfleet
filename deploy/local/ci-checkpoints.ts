/** The hosted acceptance worker uses the recovery drill's private CI bucket. */
import type { Op, Request } from "./bootstrap-vault";
import { chmod, lstat, rename, unlink, writeFile } from "node:fs/promises";
import { createHash, randomBytes } from "node:crypto";
import { join } from "node:path";
import { z } from "zod";
import { LocalBootstrapError, runOp, saveSecret } from "./bootstrap-vault";

export type CheckpointLocation = {
  readonly endpoint: string;
  readonly bucket: string;
  readonly credential_name: string;
};

const ITEM = "cloudflare-r2-ci";
const CREDENTIAL_NAME = "storage-r2-ci";
const EXCLUSIVE_CREATE = "wx";
const TEMP_SUFFIX_BYTES = 8;
const account = z.string().regex(/^[a-f0-9]{32}$/);
const bucket = z.string().min(3).max(63).regex(/^[a-z0-9][a-z0-9.-]+[a-z0-9]$/);
const recorded = z.array(z.object({
  workspace_id: z.uuidv7(), object_id: z.uuidv7(), bucket_reference: z.string(),
}));

export const CHECKPOINT_CONFIG_FILE = "ci-checkpoints.toml";

/** Returns true when target is an existing private owned regular file (0600), false on ENOENT, and throws otherwise. */
export async function hasPrivateCheckpointConfig(target: string): Promise<boolean> {
  try {
    const stat = await lstat(target);
    if (!stat.isFile() || stat.isSymbolicLink() || stat.uid !== process.getuid?.() || (stat.mode & 0o077) !== 0) {
      throw new LocalBootstrapError("acceptance state must be a private, owned regular file");
    }
    return true;
  } catch (error) {
    if (isMissingFile(error)) return false;
    throw error;
  }
}

/** Reads the non-secret R2 bucket location and credential name from 1Password. */
export async function checkpointLocation(op: Op, vault: string): Promise<CheckpointLocation> {
  const id = account.parse(await field(op, vault, "account-id"));
  return {endpoint: `https://${id}.r2.cloudflarestorage.com`, bucket: bucket.parse(await field(op, vault, "bucket")), credential_name: CREDENTIAL_NAME};
}

/** Serialises the private location so the daemon recognises storage-r2-ci on restart. */
export function checkpointToml(storage: CheckpointLocation): string {
  return ["[checkpoint.storage]", ...Object.entries(storage).map(([key, value]) => `${key} = ${JSON.stringify(value)}`), ""].join("\n");
}

/** Atomically writes the private checkpoint TOML (0600) while refusing symlinks or unsafe modes. */
export async function writeCheckpointConfig(state: string, storage: CheckpointLocation): Promise<string> {
  const target = join(state, CHECKPOINT_CONFIG_FILE);
  await hasPrivateCheckpointConfig(target);
  const pending = `${target}.${process.pid}.${randomBytes(TEMP_SUFFIX_BYTES).toString("hex")}.tmp`;
  try {
    // Uses node:fs/promises for atomic O_EXCL (flag: "wx") + mode 0600 before rename.
    await writeFile(pending, checkpointToml(storage), {flag: EXCLUSIVE_CREATE, mode: 0o600});
    await chmod(pending, 0o600);
    await rename(pending, target);
  } catch (error) {
    await unlink(pending).catch(() => undefined);
    throw error;
  }
  return target;
}

/** Only the administrative workspace can own the bag; the daemon must already load ci-checkpoints.toml. */
export async function configureCiCheckpoints(
  request: Request,
  workspaceId: string,
  configured: string | undefined,
  op: Op,
  vault: string,
): Promise<CheckpointLocation> {
  if (configured && configured !== workspaceId) throw new LocalBootstrapError("CI checkpoint storage requires the configured platform workspace");
  const storage = await checkpointLocation(op, vault);
  await saveSecret(request, workspaceId, CREDENTIAL_NAME, "platform_key", () => accessPair(op, vault));
  return storage;
}

/** The throwaway database identifies the exact objects this worker reserved, including pending purges. */
export function checkpointKeys(rows: unknown, storage: {endpoint: string; bucket: string}): string[] {
  const reference = createHash("sha256").update(`${storage.endpoint}/${storage.bucket}`).digest("hex");
  return recorded.parse(rows).map((row) => {
    if (row.bucket_reference !== reference) throw new LocalBootstrapError("CI checkpoint cleanup encountered another bucket");
    return `workspaces/${row.workspace_id}/objects/${row.object_id}`;
  });
}

async function field(op: Op, vault: string, name: string): Promise<string> {
  const value = await op(["read", "--no-newline", `op://${vault}/${ITEM}/${name}`]);
  if (!value) throw new LocalBootstrapError(`CI checkpoint storage is missing ${name}`);
  return value;
}

async function accessPair(op: Op, vault: string) {
  return {access_key_id: await field(op, vault, "access-key-id"), secret_access_key: await field(op, vault, "secret-access-key")};
}

function isMissingFile(error: unknown): boolean {
  return typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT";
}

if (import.meta.main) {
  try {
    if (process.env.GITHUB_ACTIONS !== "true" || process.env.RUNNER_ENVIRONMENT !== "github-hosted")
      throw new LocalBootstrapError("checkpoint cleanup requires a disposable GitHub-hosted worker");
    const vault = z.string().min(1).parse(process.env.ACCEPTANCE_CI_CHECKPOINT_VAULT);
    const storage = await checkpointLocation(runOp, vault);
    const keys = checkpointKeys(await Bun.stdin.json(), storage);
    if (keys.length) {
      const pair = await accessPair(runOp, vault);
      const client = new Bun.S3Client({endpoint: storage.endpoint, bucket: storage.bucket, region: "auto",
        accessKeyId: pair.access_key_id, secretAccessKey: pair.secret_access_key});
      for (const key of keys) await client.delete(key);
    }
    console.log(`Released ${keys.length} checkpoint objects owned by this acceptance job.`);
  } catch {
    console.error("Could not release the hosted acceptance job’s checkpoint objects.");
    process.exitCode = 1;
  }
}
