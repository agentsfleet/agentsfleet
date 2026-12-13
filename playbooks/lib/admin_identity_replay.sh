#!/usr/bin/env bash
# Opens the platform administrator's account in a freshly wiped database.
#
# A wipe removes the identity rows but not the Clerk user, and signing in
# opens nothing, so the account comes back only from the `user.created` event
# Clerk delivered at sign-up. This sends that event again: the user as Clerk
# holds it now, signed with the instance's webhook secret, to the daemon's
# identity route. The daemon opens the account and writes the new tenant into
# Clerk's public metadata before it answers, replacing `scopes` with the owner
# grant, so the scopes held before the replay and the platform scopes are
# merged back afterwards.
#
# The daemon replaces `scopes` on EVERY `user.created` it receives, so a later
# resend from the Clerk dashboard drops the platform scopes again; run this
# script instead of resending.
#
# The Clerk user is never deleted or recreated: it keeps its identifier and its
# sign-in methods, such as a Google login.
#
# Required:
#   ENV=dev|prod
#   ALLOW_VAULT_READS=1              reads agentsfleet-admin and clerk-<ENV>
#   ALLOW_PLATFORM_SECRET_WRITES=1   opens the account and writes Clerk metadata
# Optional:
#   VAULT   the 1Password vault (default ZMB_CD_DEV on dev, ZMB_CD_PROD on prod)
#
# Prints the administrator's workspace ID, an identifier rather than a secret.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"
# shellcheck source=playbooks/lib/common.sh
source "$script_dir/common.sh"

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool curl
playbooks_require_tool jq
playbooks_require_tool bun

if [ "${ALLOW_PLATFORM_SECRET_WRITES:-0}" != "1" ]; then
  echo "ERROR: platform-secret write approval required." >&2
  echo "Set ALLOW_PLATFORM_SECRET_WRITES=1 after Indy approves the target." >&2
  exit 1
fi

env_name="${ENV:-}"
case "$env_name" in
  dev)
    vault="${VAULT:-ZMB_CD_DEV}"
    api_base="https://api-dev.agentsfleet.net"
    ;;
  prod)
    vault="${VAULT:-ZMB_CD_PROD}"
    api_base="https://api.agentsfleet.net"
    ;;
  *)
    echo "ERROR: ENV must be dev or prod" >&2
    exit 2
    ;;
esac
clerk_item="clerk-$env_name"

readonly CLERK_API="https://api.clerk.com/v1"
readonly IDENTITY_ROUTE="/v1/auth/identity-events/clerk"
# The scopes `agentsfleet whoami` must list before the platform commands run
# (playbooks/operations/admin_bootstrap/001_playbook.md, step 2).
readonly PLATFORM_SCOPES="runner:register runner:write stream:read model:admin platform-key:admin workspace:any"
# The verifier and the acceptance suite's signer share this rule
# (cli/test/acceptance/fixtures/svix.ts).
readonly svix_signer="$repo_root/cli/test/acceptance/fixtures/svix.ts"

umask 077
work_dir="$(mktemp -d)"
clerk_conf="$work_dir/clerk.conf"
webhook_secret_file="$work_dir/webhook-secret"
users_file="$work_dir/users.json"
user_file="$work_dir/user.json"
held_file="$work_dir/held.json"
event_file="$work_dir/event.json"
webhook_conf="$work_dir/webhook.conf"
answer_file="$work_dir/answer.json"
metadata_file="$work_dir/metadata.json"
# Set once the tenant is cleared in Clerk; from then on a failure leaves the
# administrator without a tenant claim until a rerun finishes.
tenant_cleared=0

cleanup() {
  local status=$?
  rm -rf -- "$work_dir"
  if [ "$status" -ne 0 ] && [ "$tenant_cleared" = "1" ]; then
    echo "The tenant claim was cleared in Clerk; run this again to finish." >&2
  fi
}
trap cleanup EXIT

# An assignment, so a failed vault read stops the script here; printf is a
# builtin, so the key never reaches a process argument.
clerk_secret_key="$(op read "op://$vault/$clerk_item/secret-key")"
printf 'fail\nsilent\nshow-error\n' >"$clerk_conf"
printf 'header = "Authorization: Bearer %s"\n' "$clerk_secret_key" >>"$clerk_conf"
printf 'header = "Content-Type: application/json"\n' >>"$clerk_conf"
unset clerk_secret_key
op read "op://$vault/$clerk_item/webhook-secret" >"$webhook_secret_file"
admin_email="$(op read "op://$vault/agentsfleet-admin/username")"
if [ -z "$admin_email" ]; then
  echo "ERROR: agentsfleet-admin/username is empty" >&2
  exit 1
fi

curl --config "$clerk_conf" --get \
  --data-urlencode "email_address=$admin_email" \
  --output "$users_file" \
  "$CLERK_API/users"
user_count="$(jq 'length' "$users_file")"
case "$user_count" in
  1) ;;
  0)
    echo "ERROR: no Clerk user has the agentsfleet-admin email." >&2
    echo "Sign up once at the $env_name dashboard with it, then run this again to merge the platform scopes." >&2
    exit 1
    ;;
  *)
    echo "ERROR: $user_count Clerk users have the agentsfleet-admin email; expected one." >&2
    echo "Resolve the duplicate in the Clerk dashboard, then run this again." >&2
    exit 1
    ;;
esac
jq '.[0]' "$users_file" >"$user_file"
user_id="$(jq -er '.id | strings' "$user_file")"

# The daemon opens the account under the verified primary address alone
# (identity_event.rs, `verified_email`), so platform scopes go only to the user
# whose verified primary address is the administrator's.
primary_is_admin="$(jq -r --arg admin "$admin_email" '
  .primary_email_address_id as $primary
  | any(.email_addresses[]?; .id == $primary
      and .verification.status == "verified"
      and (.email_address | ascii_downcase) == ($admin | ascii_downcase))
' "$user_file")"
if [ "$primary_is_admin" != "true" ]; then
  echo "ERROR: Clerk user $user_id does not hold the agentsfleet-admin email as its verified primary address." >&2
  exit 1
fi
cp "$user_file" "$held_file"

# The event Clerk sends carries the user object as `data`, unchanged.
jq '{type: "user.created", object: "event", data: .}' "$user_file" >"$event_file"

SVIX_SIGNER="$svix_signer" \
  SVIX_SECRET_FILE="$webhook_secret_file" \
  SVIX_SECRET_REF="op://$vault/$clerk_item/webhook-secret" \
  SVIX_BODY_FILE="$event_file" \
  bun -e '
    const fs = require("node:fs");
    const { newMsgId, signSvix } = await import(process.env.SVIX_SIGNER);
    const secret = fs.readFileSync(process.env.SVIX_SECRET_FILE, "utf8").trim();
    if (!secret.startsWith("whsec_")) {
      console.error(`ERROR: ${process.env.SVIX_SECRET_REF} is not a Svix secret (whsec_...)`);
      process.exit(1);
    }
    const body = fs.readFileSync(process.env.SVIX_BODY_FILE, "utf8");
    const headers = signSvix(secret, newMsgId("msg_admin_replay"), body);
    const lines = ["silent", "show-error", `header = "Content-Type: application/json"`];
    for (const [name, value] of Object.entries(headers)) lines.push(`header = "${name}: ${value}"`);
    process.stdout.write(lines.join("\n") + "\n");
  ' >"$webhook_conf"
rm -f -- "$webhook_secret_file"

# Cleared first, so a tenant read back after the replay can only be the one the
# daemon wrote: a refused write-back still answers 200 (identity_route.rs,
# `write_back`), and a tenant left from before a wipe would otherwise pass.
printf '{"public_metadata":{"tenant_id":null}}\n' >"$metadata_file"
curl --config "$clerk_conf" \
  --request PATCH \
  --data-binary "@$metadata_file" \
  --output /dev/null \
  "$CLERK_API/users/$user_id/metadata"
tenant_cleared=1

# No `fail` in this config: a refusal's problem code names its cause, such as
# a bad signature or a clock skew, and contains no secret.
http_status="$(curl --config "$webhook_conf" \
  --request POST \
  --data-binary "@$event_file" \
  --output "$answer_file" \
  --write-out '%{http_code}' \
  "$api_base$IDENTITY_ROUTE")"
if [ "$http_status" != "200" ]; then
  problem="$(jq -r '"\(.error_code // "no code"): \(.detail // .title // "no detail")"' \
    "$answer_file" 2>/dev/null || echo "an unreadable body")"
  echo "ERROR: the identity route answered $http_status, $problem" >&2
  exit 1
fi
workspace_id="$(jq -r '.workspace_id // ""' "$answer_file")"
created="$(jq -r '.created // false' "$answer_file")"
if [ -z "$workspace_id" ]; then
  echo "ERROR: the identity route answered without a workspace_id" >&2
  exit 1
fi

# The daemon writes the tenant before it answers (identity_route.rs,
# `bootstrap_signup` calls `write_back` before it returns), so one read settles it.
curl --config "$clerk_conf" --output "$user_file" "$CLERK_API/users/$user_id"
tenant_id="$(jq -r '.public_metadata.tenant_id // ""' "$user_file")"
if [ -z "$tenant_id" ]; then
  echo "ERROR: the account opened but its tenant did not reach Clerk." >&2
  echo "Read the daemon log for the metadata write-back failure." >&2
  exit 1
fi

jq --arg platform "$PLATFORM_SCOPES" --slurpfile held "$held_file" '
  def scopes: (.public_metadata.scopes // "")
    | if type == "array" then . else (tostring | split(" ")) end;
  {public_metadata: {scopes: (($held[0] | scopes) + scopes + ($platform | split(" "))
      | map(select(. != "")) | reduce .[] as $s ([]; if index($s) then . else . + [$s] end)
      | join(" "))}}
' "$user_file" >"$metadata_file"
curl --config "$clerk_conf" \
  --request PATCH \
  --data-binary "@$metadata_file" \
  --output "$user_file" \
  "$CLERK_API/users/$user_id/metadata"

missing="$(jq -r --arg platform "$PLATFORM_SCOPES" '
  (.public_metadata.scopes // "" | if type == "array" then . else split(" ") end) as $held
  | [$platform | split(" ")[] | select(. as $s | $held | index($s) | not)] | join(" ")
' "$user_file")"
if [ -n "$missing" ]; then
  echo "ERROR: Clerk metadata still lacks platform scopes: $missing" >&2
  exit 1
fi

echo "✓ $env_name administrator account opened (new account: $created)"
echo "✓ platform scopes present in Clerk metadata"
echo "workspace_id=$workspace_id"
