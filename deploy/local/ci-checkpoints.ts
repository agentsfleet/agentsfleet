/** The hosted acceptance worker uses the recovery drill's private CI bucket. */
import { createHash } from "node:crypto";
import { z } from "zod";
import { LocalBootstrapError, runOp, saveSecret, type Op, type Request } from "./bootstrap-vault";

const ITEM = "cloudflare-r2-ci";
const CREDENTIAL_NAME = "storage-r2-ci";
const account = z.string().regex(/^[a-f0-9]{32}$/);
const bucket = z.string().min(3).max(63).regex(/^[a-z0-9][a-z0-9.-]+[a-z0-9]$/);

async function field(op: Op, vault: string, name: string): Promise<string> {
  const value = await op(["read", "--no-newline", `op://${vault}/${ITEM}/${name}`]);
  if (!value) throw new LocalBootstrapError(`CI checkpoint storage is missing ${name}`);
  return value;
}

async function location(op: Op, vault: string) {
  const id = account.parse(await field(op, vault, "account-id"));
  return {endpoint: `https://${id}.r2.cloudflarestorage.com`, bucket: bucket.parse(await field(op, vault, "bucket")), credential_name: CREDENTIAL_NAME};
}

/** The private location is selected on the daemon's post-bootstrap restart. */
export function checkpointToml(storage: Awaited<ReturnType<typeof location>>): string {
  return ["[checkpoint.storage]", ...Object.entries(storage).map(([key, value]) => `${key} = ${JSON.stringify(value)}`), ""].join("\n");
}

async function accessPair(op: Op, vault: string) {
  return {access_key_id: await field(op, vault, "access-key-id"), secret_access_key: await field(op, vault, "secret-access-key")};
}

/** Only the administrative workspace can own the bag. The daemon receives its location after bootstrap. */
export async function configureCiCheckpoints(request: Request, workspaceId: string, configured: string | undefined, op: Op, vault: string) {
  if (configured && configured !== workspaceId) throw new LocalBootstrapError("CI checkpoint storage requires the configured platform workspace");
  const storage = await location(op, vault);
  await saveSecret(request, workspaceId, CREDENTIAL_NAME, "platform_key", () => accessPair(op, vault));
  return storage;
}

const recorded = z.array(z.object({
  workspace_id: z.uuidv7(), object_id: z.uuidv7(), bucket_reference: z.string(),
}));

/** The throwaway database identifies the exact objects this worker reserved, including pending purges. */
export function checkpointKeys(rows: unknown, storage: {endpoint: string; bucket: string}): string[] {
  const reference = createHash("sha256").update(`${storage.endpoint}/${storage.bucket}`).digest("hex");
  return recorded.parse(rows).map((row) => {
    if (row.bucket_reference !== reference) throw new LocalBootstrapError("CI checkpoint cleanup encountered another bucket");
    return `workspaces/${row.workspace_id}/objects/${row.object_id}`;
  });
}

if (import.meta.main) {
  try {
    if (process.env.GITHUB_ACTIONS !== "true" || process.env.RUNNER_ENVIRONMENT !== "github-hosted")
      throw new LocalBootstrapError("checkpoint cleanup requires a disposable GitHub-hosted worker");
    const vault = z.string().min(1).parse(process.env.ACCEPTANCE_CI_CHECKPOINT_VAULT);
    const storage = await location(runOp, vault);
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
