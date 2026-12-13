#!/usr/bin/env bash
#
# Shared by the administrator identity replay's two suites
# (admin_identity_replay_test.sh and admin_identity_replay_refusals_test.sh).
#
# The vault (`op`) and every network call (`curl`) are stubs that record what
# they were asked; `bun` and `jq` are real, so the event the script signs and
# the scopes it merges are the script's own output. Sourced, never run.

support_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script_under_test="$support_dir/admin_identity_replay.sh"

readonly CLERK_SECRET="clerk-secret-key-sentinel"
# The HMAC key is printable so `openssl dgst -hmac` takes it as a string on
# both OpenSSL and LibreSSL; the secret is its base64 form behind `whsec_`.
readonly HMAC_WORD="identity-replay-test"
WEBHOOK_SECRET="whsec_$(printf '%s' "$HMAC_WORD" | base64)"
readonly WEBHOOK_SECRET
readonly ADMIN_EMAIL="admin@example.test"
readonly OLD_TENANT="0190f5a2-0000-7000-8000-00000000aaaa"
readonly NEW_TENANT="0190f5a2-0000-7000-8000-00000000bbbb"
readonly WORKSPACE_ID="0190f5a2-4b2d-7c11-8d5e-2a5f31d98210"
readonly PLATFORM="runner:register runner:write stream:read model:admin platform-key:admin workspace:any"
approved=(ENV=dev ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1)

passed=0
failed=0

ok() {
  printf 'ok   %s\n' "$1"
  passed=$((passed + 1))
}

bad() {
  printf 'FAIL %s\n       %s\n' "$1" "$2" >&2
  failed=$((failed + 1))
}

finish() {
  printf '\n%d passed, %d failed\n' "$passed" "$failed"
  [ "$failed" -eq 0 ]
}

work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT
stub_dir="$work_dir/bin"
mkdir -p "$stub_dir"

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$CASE_DIR/op.log"
if [ "${1:-}" = "whoami" ]; then
  exit 0
fi
case "${2:-}" in
  */secret-key)
    if [ "${OP_FAIL_SECRET_KEY:-0}" = "1" ]; then
      echo "[ERROR] item not found" >&2
      exit 1
    fi
    printf '%s\n' "$STUB_CLERK_SECRET"
    ;;
  */webhook-secret)
    if [ "${OP_FAIL_WEBHOOK_SECRET:-0}" = "1" ]; then
      echo "[ERROR] item not found" >&2
      exit 1
    fi
    printf '%s\n' "$STUB_WEBHOOK_SECRET"
    ;;
  */agentsfleet-admin/username)
    if [ "${OP_EMPTY_EMAIL:-0}" != "1" ]; then
      printf 'admin@example.test\n'
    fi
    ;;
  *)
    echo "unexpected op read: ${2:-}" >&2
    exit 1
    ;;
esac
STUB

# Records every call in calls.log, the users query in query.log, and each
# metadata patch's body (tenant.json for the clear, metadata.json for scopes).
cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$CASE_DIR/argv.log"
config="" output="" method="" payload="" url="" write_out=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --config) config="$2"; shift 2 ;;
    --output) output="$2"; shift 2 ;;
    --request) method="$2"; shift 2 ;;
    --data-binary) payload="${2#@}"; shift 2 ;;
    --data-urlencode) printf '%s\n' "$2" >>"$CASE_DIR/query.log"; shift 2 ;;
    --write-out) write_out="$2"; shift 2 ;;
    --get) shift ;;
    *) url="$1"; shift ;;
  esac
done
method="${method:-GET}"
printf '%s %s\n' "$method" "$url" >>"$CASE_DIR/calls.log"
case "$method $url" in
  "GET https://api.clerk.com/v1/users")
    cp "$config" "$CASE_DIR/clerk.conf"
    cp "$CASE_DIR/users.json" "$output"
    ;;
  "POST https://api"*".agentsfleet.net/v1/auth/identity-events/clerk")
    cp "$config" "$CASE_DIR/webhook.conf"
    cp "$payload" "$CASE_DIR/event.json"
    cp "$CASE_DIR/answer.json" "$output"
    if [ -n "$write_out" ]; then printf '%s' "${STUB_POST_STATUS:-200}"; fi
    ;;
  "GET https://api.clerk.com/v1/users/"*)
    cp "$CASE_DIR/user_after.json" "$output"
    ;;
  "PATCH https://api.clerk.com/v1/users/"*"/metadata")
    if jq -e '.public_metadata | has("scopes") | not' "$payload" >/dev/null; then
      cp "$payload" "$CASE_DIR/tenant.json"
      printf '{}\n' >"$output"
      exit 0
    fi
    cp "$payload" "$CASE_DIR/metadata.json"
    jq --slurpfile patch "$payload" --arg drop "${DROP_SCOPE:-}" '
      .public_metadata.scopes = ($patch[0].public_metadata.scopes
        | split(" ") | map(select(. != $drop)) | join(" "))
    ' "$CASE_DIR/user_after.json" >"$output"
    ;;
  *)
    echo "unexpected curl call: $method $url" >&2
    exit 99
    ;;
esac
STUB
chmod +x "$stub_dir/op" "$stub_dir/curl"

# A Clerk user as the Backend API returns it, with a verified primary address.
# $1 tenant, $2 scopes as JSON.
user_json() {
  jq -n --arg tenant "$1" --argjson scopes "$2" --arg email "$ADMIN_EMAIL" '{
    id: "user_test_admin",
    primary_email_address_id: "idn_admin",
    email_addresses: [{id: "idn_admin", email_address: $email,
      verification: {status: "verified"}}],
    public_metadata: {tenant_id: $tenant, scopes: $scopes}
  }'
}

# A case directory holding the happy path: one user from the wiped database
# holding a scope the owner grant lacks, an answer that opened a new account,
# and the owner grant the daemon wrote with the new tenant.
new_case() {
  local case_dir="$work_dir/$1"
  mkdir -p "$case_dir"
  user_json "$OLD_TENANT" '"fleet:admin runner:tenant"' | jq -s . >"$case_dir/users.json"
  jq -n --arg ws "$WORKSPACE_ID" \
    '{workspace_id: $ws, workspace_name: "proud-test", created: true}' >"$case_dir/answer.json"
  user_json "$NEW_TENANT" '"fleet:admin schedule:write"' >"$case_dir/user_after.json"
  : >"$case_dir/op.log"
  : >"$case_dir/argv.log"
  : >"$case_dir/calls.log"
  : >"$case_dir/query.log"
  printf '%s' "$case_dir"
}

# Rewrites one case file in place with a jq filter. $1 file, $2 filter.
edit_json() {
  jq "$2" "$1" >"$1.next" && mv "$1.next" "$1"
}

# Runs the script against a case directory; extra arguments are `env`
# assignments. Prints the exit status.
run_replay() {
  local case_dir="$1"
  shift
  local status=0
  env -i PATH="${stub_dir}:$PATH" HOME="$HOME" CASE_DIR="$case_dir" \
    STUB_CLERK_SECRET="$CLERK_SECRET" STUB_WEBHOOK_SECRET="$WEBHOOK_SECRET" \
    "$@" bash "$script_under_test" >"$case_dir/stdout" 2>"$case_dir/stderr" || status=$?
  printf '%s' "$status"
}

# The value of one `header = "<name>: <value>"` line in a curl config.
config_header() {
  sed -n "s/^header = \"${1}: \\(.*\\)\"\$/\\1/p" "$2"
}
