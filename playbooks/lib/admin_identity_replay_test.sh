#!/usr/bin/env bash
#
# Guards the administrator identity replay.
#
# The vault (`op`) and every network call (`curl`) are stubs that record what
# they were asked; `bun` and `jq` are real, so the event the script signs and
# the scopes it merges are the script's own output. The signature is checked
# here with `openssl`, independently of the signer the script imports, against
# the Svix rule: base64(HMAC-SHA256(key, "<id>.<timestamp>.<body>")).
#
# Most cases are refusals, and each asserts what did NOT happen after it: no
# vault read before approval, no event sent for an ambiguous user, no metadata
# write for an account whose tenant never reached Clerk.

set -uo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script_under_test="$script_dir/admin_identity_replay.sh"

readonly CLERK_SECRET="clerk-secret-key-sentinel"
# The HMAC key is printable so `openssl dgst -hmac` takes it as a string on
# both OpenSSL and LibreSSL; the secret is its base64 form behind `whsec_`.
readonly HMAC_WORD="identity-replay-test"
WEBHOOK_SECRET="whsec_$(printf '%s' "$HMAC_WORD" | base64)"
readonly WEBHOOK_SECRET
readonly OLD_TENANT="0190f5a2-0000-7000-8000-00000000aaaa"
readonly NEW_TENANT="0190f5a2-0000-7000-8000-00000000bbbb"
readonly WORKSPACE_ID="0190f5a2-4b2d-7c11-8d5e-2a5f31d98210"
readonly PLATFORM="runner:register runner:write stream:read model:admin platform-key:admin workspace:any"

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
  */secret-key) printf '%s\n' "$STUB_CLERK_SECRET" ;;
  */webhook-secret) printf '%s\n' "$STUB_WEBHOOK_SECRET" ;;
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

cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$CASE_DIR/argv.log"
config=""
output=""
method=""
payload=""
url=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --config) config="$2"; shift 2 ;;
    --output) output="$2"; shift 2 ;;
    --request) method="$2"; shift 2 ;;
    --data-binary) payload="${2#@}"; shift 2 ;;
    --data-urlencode) shift 2 ;;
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
  "POST https://api-dev.agentsfleet.net/v1/auth/identity-events/clerk")
    cp "$config" "$CASE_DIR/webhook.conf"
    cp "$payload" "$CASE_DIR/event.json"
    cp "$CASE_DIR/answer.json" "$output"
    ;;
  "GET https://api.clerk.com/v1/users/"*)
    cp "$CASE_DIR/user_after.json" "$output"
    ;;
  "PATCH https://api.clerk.com/v1/users/"*"/metadata")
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

# A Clerk user as the users endpoint returns it. $1 tenant, $2 scopes as JSON.
user_json() {
  jq -n --arg tenant "$1" --argjson scopes "$2" '{
    id: "user_test_admin",
    email_addresses: [{email_address: "admin@example.test"}],
    public_metadata: {tenant_id: $tenant, scopes: $scopes}
  }'
}

# A case directory holding the happy path: one user from the wiped database,
# an answer that opened a new account, and the owner grant the daemon wrote.
new_case() {
  local case_dir="$work_dir/$1"
  mkdir -p "$case_dir"
  user_json "$OLD_TENANT" '"fleet:admin runner:write"' | jq -s . >"$case_dir/users.json"
  jq -n --arg ws "$WORKSPACE_ID" \
    '{workspace_id: $ws, workspace_name: "proud-test", created: true}' >"$case_dir/answer.json"
  user_json "$NEW_TENANT" '"fleet:admin schedule:write"' >"$case_dir/user_after.json"
  : >"$case_dir/op.log"
  : >"$case_dir/argv.log"
  : >"$case_dir/calls.log"
  printf '%s' "$case_dir"
}

# Runs the script against a case directory; extra arguments are `env`
# assignments. Prints the exit status.
run_replay() {
  local case_dir="$1"
  shift
  local status=0
  env -i PATH="$stub_dir:$PATH" HOME="$HOME" CASE_DIR="$case_dir" \
    STUB_CLERK_SECRET="$CLERK_SECRET" STUB_WEBHOOK_SECRET="$WEBHOOK_SECRET" \
    "$@" bash "$script_under_test" >"$case_dir/stdout" 2>"$case_dir/stderr" || status=$?
  printf '%s' "$status"
}

approved=(ENV=dev ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1)

# The value of one `header = "<name>: <value>"` line in a curl config.
config_header() {
  sed -n "s/^header = \"$1: \\(.*\\)\"\$/\\1/p" "$2"
}

test_should_refuse_without_write_approval_before_any_vault_read() {
  local name="should_refuse_without_write_approval_before_any_vault_read"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=dev ALLOW_VAULT_READS=1)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 without ALLOW_PLATFORM_SECRET_WRITES, got $status"
  elif grep -q '^read ' "$case_dir/op.log"; then
    bad "$name" "the vault was read before the write approval was checked"
  else
    ok "$name"
  fi
}

test_should_refuse_an_unknown_environment_before_any_vault_read() {
  local name="should_refuse_an_unknown_environment_before_any_vault_read"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=staging ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1)"
  if [ "$status" != "2" ]; then
    bad "$name" "expected exit 2 for ENV=staging, got $status"
  elif grep -q '^read ' "$case_dir/op.log"; then
    bad "$name" "the vault was read for an environment the script refuses"
  else
    ok "$name"
  fi
}

test_should_refuse_an_empty_admin_email_before_calling_clerk() {
  local name="should_refuse_an_empty_admin_email_before_calling_clerk"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}" OP_EMPTY_EMAIL=1)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 for an empty username, got $status"
  elif [ -s "$case_dir/calls.log" ]; then
    bad "$name" "the script called out with no email: $(paste -sd ' ' "$case_dir/calls.log")"
  elif ! grep -q 'agentsfleet-admin/username is empty' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the empty field: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

# $1 test name, $2 the users endpoint's answer, $3 the count the error names.
assert_refuses_user_count() {
  local name="$1" users="$2" count="$3"
  local case_dir status
  case_dir="$(new_case "$name")"
  printf '%s\n' "$users" >"$case_dir/users.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif grep -q '^POST ' "$case_dir/calls.log"; then
    bad "$name" "an event was sent although the user was not unique"
  elif ! grep -q "found $count\\." "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the count $count: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_refuse_when_no_clerk_user_has_the_email() {
  assert_refuses_user_count should_refuse_when_no_clerk_user_has_the_email '[]' 0
}

test_should_refuse_when_two_clerk_users_share_the_email() {
  local one
  one="$(user_json "$OLD_TENANT" '"fleet:admin"')"
  assert_refuses_user_count should_refuse_when_two_clerk_users_share_the_email \
    "[$one,$one]" 2
}

test_should_replay_a_signed_user_created_event_and_merge_platform_scopes() {
  local name="should_replay_a_signed_user_created_event_and_merge_platform_scopes"
  local case_dir status id ts signature expected_signature expected_scopes
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got $status: $(cat "$case_dir/stderr")"
    return
  fi

  if ! jq -e --slurpfile users "$case_dir/users.json" \
    '. == {type: "user.created", object: "event", data: $users[0][0]}' \
    "$case_dir/event.json" >/dev/null; then
    bad "$name" "the event is not the Clerk user wrapped as user.created: $(cat "$case_dir/event.json")"
    return
  fi

  id="$(config_header svix-id "$case_dir/webhook.conf")"
  ts="$(config_header svix-timestamp "$case_dir/webhook.conf")"
  signature="$(config_header svix-signature "$case_dir/webhook.conf")"
  expected_signature="v1,$({
    printf '%s.%s.' "$id" "$ts"
    cat "$case_dir/event.json"
  } | openssl dgst -sha256 -hmac "$HMAC_WORD" -binary | base64)"
  if [[ "$id" != msg_admin_replay_* ]] || [ -z "$ts" ]; then
    bad "$name" "the Svix id or timestamp header is missing: id='$id' ts='$ts'"
    return
  fi
  if [ "$signature" != "$expected_signature" ]; then
    bad "$name" "signature '$signature' is not '$expected_signature'"
    return
  fi

  # The owner grant the daemon wrote stays, and the platform scopes follow it.
  expected_scopes="fleet:admin schedule:write $PLATFORM"
  if ! jq -e --arg scopes "$expected_scopes" \
    '. == {public_metadata: {scopes: $scopes}}' "$case_dir/metadata.json" >/dev/null; then
    bad "$name" "metadata payload is not '$expected_scopes': $(cat "$case_dir/metadata.json")"
    return
  fi

  if ! grep -qx "workspace_id=$WORKSPACE_ID" "$case_dir/stdout"; then
    bad "$name" "the workspace line is missing: $(cat "$case_dir/stdout")"
  elif ! grep -q '(new account: true)' "$case_dir/stdout"; then
    bad "$name" "the output does not say a new account opened: $(cat "$case_dir/stdout")"
  elif grep -q "$CLERK_SECRET" "$case_dir/stdout" "$case_dir/stderr" "$case_dir/argv.log"; then
    bad "$name" "the Clerk secret key reached output or a process argument"
  elif grep -q 'whsec_' "$case_dir/stdout" "$case_dir/stderr" "$case_dir/argv.log"; then
    bad "$name" "the webhook secret reached output or a process argument"
  elif ! grep -qx "header = \"Authorization: Bearer $CLERK_SECRET\"" "$case_dir/clerk.conf"; then
    bad "$name" "the Clerk key did not travel in the curl config"
  else
    ok "$name"
  fi
}

# A delivery the daemon has already seen opens nothing and leaves the tenant
# where it was; that is a replay, not a failed write-back.
test_should_accept_a_replay_that_opens_no_new_account() {
  local name="should_accept_a_replay_that_opens_no_new_account"
  local case_dir status
  case_dir="$(new_case "$name")"
  jq '.created = false' "$case_dir/answer.json" >"$case_dir/answer.next"
  mv "$case_dir/answer.next" "$case_dir/answer.json"
  user_json "$OLD_TENANT" '"fleet:admin"' >"$case_dir/user_after.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0 for a replay, got $status: $(cat "$case_dir/stderr")"
  elif ! grep -q '(new account: false)' "$case_dir/stdout"; then
    bad "$name" "the output does not report a replay: $(cat "$case_dir/stdout")"
  else
    ok "$name"
  fi
}

test_should_refuse_a_new_account_whose_tenant_never_reached_clerk() {
  local name="should_refuse_a_new_account_whose_tenant_never_reached_clerk"
  local case_dir status
  case_dir="$(new_case "$name")"
  user_json "$OLD_TENANT" '"fleet:admin"' >"$case_dir/user_after.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 when the old tenant is still in Clerk, got $status"
  elif grep -q '^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "scopes were written for an account whose tenant did not reach Clerk"
  else
    ok "$name"
  fi
}

test_should_refuse_an_answer_without_a_workspace() {
  local name="should_refuse_an_answer_without_a_workspace"
  local case_dir status
  case_dir="$(new_case "$name")"
  printf '{}\n' >"$case_dir/answer.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 for an answer with no workspace_id, got $status"
  elif grep -q '^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "scopes were written although no account was confirmed"
  elif ! grep -q 'without a workspace_id' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the missing field: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_merge_an_array_scope_claim_without_duplicates() {
  local name="should_merge_an_array_scope_claim_without_duplicates"
  local case_dir status expected
  case_dir="$(new_case "$name")"
  user_json "$NEW_TENANT" '["fleet:admin", "workspace:any"]' >"$case_dir/user_after.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  expected="fleet:admin workspace:any runner:register runner:write stream:read model:admin platform-key:admin"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got $status: $(cat "$case_dir/stderr")"
  elif ! jq -e --arg scopes "$expected" \
    '.public_metadata.scopes == $scopes' "$case_dir/metadata.json" >/dev/null; then
    bad "$name" "metadata payload is not '$expected': $(cat "$case_dir/metadata.json")"
  else
    ok "$name"
  fi
}

test_should_refuse_when_clerk_drops_a_platform_scope() {
  local name="should_refuse_when_clerk_drops_a_platform_scope"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}" DROP_SCOPE=workspace:any)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 when Clerk kept no workspace:any, got $status"
  elif ! grep -q 'lacks platform scopes: workspace:any$' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the missing scope: $(cat "$case_dir/stderr")"
  elif grep -q '^workspace_id=' "$case_dir/stdout"; then
    bad "$name" "the workspace was reported although the scopes are incomplete"
  else
    ok "$name"
  fi
}

test_should_refuse_without_write_approval_before_any_vault_read
test_should_refuse_an_unknown_environment_before_any_vault_read
test_should_refuse_an_empty_admin_email_before_calling_clerk
test_should_refuse_when_no_clerk_user_has_the_email
test_should_refuse_when_two_clerk_users_share_the_email
test_should_replay_a_signed_user_created_event_and_merge_platform_scopes
test_should_accept_a_replay_that_opens_no_new_account
test_should_refuse_a_new_account_whose_tenant_never_reached_clerk
test_should_refuse_an_answer_without_a_workspace
test_should_merge_an_array_scope_claim_without_duplicates
test_should_refuse_when_clerk_drops_a_platform_scope

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
