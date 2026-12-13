#!/usr/bin/env bash
#
# Guards what the administrator identity replay sends and writes when it
# succeeds; admin_identity_replay_refusals_test.sh guards what it refuses.
#
# The signature is checked here with `openssl`, independently of the signer
# the script imports, against the Svix rule:
# base64(HMAC-SHA256(key, "<id>.<timestamp>.<body>")).

set -uo pipefail

# shellcheck source=playbooks/lib/admin_identity_replay_test_support.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/admin_identity_replay_test_support.sh"

test_should_send_the_clerk_user_as_a_signed_user_created_event() {
  local name="should_send_the_clerk_user_as_a_signed_user_created_event"
  local case_dir status id ts signature expected
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got ${status}: $(cat "$case_dir/stderr")"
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
  expected="v1,$({
    printf '%s.%s.' "$id" "$ts"
    cat "$case_dir/event.json"
  } | openssl dgst -sha256 -hmac "$HMAC_WORD" -binary | base64)"
  if [[ "$id" != msg_admin_replay_* ]] || [ -z "$ts" ]; then
    bad "$name" "the Svix id or timestamp header is missing: id='$id' ts='$ts'"
  elif [ "$signature" != "$expected" ]; then
    bad "$name" "signature '$signature' is not '$expected'"
  elif [ "$(cat "$case_dir/query.log")" != "email_address=$ADMIN_EMAIL" ]; then
    bad "$name" "the users query is not the administrator's email: $(cat "$case_dir/query.log")"
  else
    ok "$name"
  fi
}

# Every request names the one user the email matched, in this order: the
# lookup, the tenant clear, the replay, the read-back, the scope merge.
test_should_clear_the_tenant_then_merge_held_and_platform_scopes() {
  local name="should_clear_the_tenant_then_merge_held_and_platform_scopes"
  local case_dir status expected_calls expected_scopes
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  expected_calls="GET https://api.clerk.com/v1/users
PATCH https://api.clerk.com/v1/users/user_test_admin/metadata
POST https://api-dev.agentsfleet.net/v1/auth/identity-events/clerk
GET https://api.clerk.com/v1/users/user_test_admin
PATCH https://api.clerk.com/v1/users/user_test_admin/metadata"
  # The scope held before the wipe, then the owner grant the daemon wrote,
  # then the platform scopes.
  expected_scopes="fleet:admin runner:tenant schedule:write $PLATFORM"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got ${status}: $(cat "$case_dir/stderr")"
  elif [ "$(cat "$case_dir/calls.log")" != "$expected_calls" ]; then
    bad "$name" "the calls differ: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! jq -e '. == {public_metadata: {tenant_id: null}}' "$case_dir/tenant.json" >/dev/null; then
    bad "$name" "the clear is not a null tenant_id: $(cat "$case_dir/tenant.json")"
  elif ! jq -e --arg scopes "$expected_scopes" \
    '. == {public_metadata: {scopes: $scopes}}' "$case_dir/metadata.json" >/dev/null; then
    bad "$name" "metadata payload is not '$expected_scopes': $(cat "$case_dir/metadata.json")"
  elif ! grep -qx "workspace_id=$WORKSPACE_ID" "$case_dir/stdout" ||
    ! grep -q '(new account: true)' "$case_dir/stdout"; then
    bad "$name" "the output lacks the workspace or the new-account line: $(cat "$case_dir/stdout")"
  else
    ok "$name"
  fi
}

test_should_keep_both_secrets_out_of_output_and_process_arguments() {
  local name="should_keep_both_secrets_out_of_output_and_process_arguments"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got ${status}: $(cat "$case_dir/stderr")"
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

# A delivery the daemon has already seen opens nothing; the daemon still
# writes the tenant, so the read-back holds one.
test_should_accept_a_replay_that_opens_no_new_account() {
  local name="should_accept_a_replay_that_opens_no_new_account"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/answer.json" '.created = false'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0 for a replay, got ${status}: $(cat "$case_dir/stderr")"
  elif ! grep -q '(new account: false)' "$case_dir/stdout"; then
    bad "$name" "the output does not report a replay: $(cat "$case_dir/stdout")"
  else
    ok "$name"
  fi
}

# Clerk keeps an address as the person typed it; the vault item may not.
test_should_accept_a_primary_address_that_differs_only_in_case() {
  local name="should_accept_a_primary_address_that_differs_only_in_case"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/users.json" '.[0].email_addresses[0].email_address = "Admin@Example.TEST"'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0 for a case-only difference, got ${status}: $(cat "$case_dir/stderr")"
  elif [ ! -e "$case_dir/metadata.json" ]; then
    bad "$name" "the scopes were never written"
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
  expected="fleet:admin runner:tenant workspace:any runner:register runner:write stream:read model:admin platform-key:admin"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got ${status}: $(cat "$case_dir/stderr")"
  elif ! jq -e --arg scopes "$expected" \
    '.public_metadata.scopes == $scopes' "$case_dir/metadata.json" >/dev/null; then
    bad "$name" "metadata payload is not '$expected': $(cat "$case_dir/metadata.json")"
  else
    ok "$name"
  fi
}

test_should_target_the_production_api_and_vault_on_prod() {
  local name="should_target_the_production_api_and_vault_on_prod"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=prod ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1)"
  if [ "$status" != "0" ]; then
    bad "$name" "expected exit 0, got ${status}: $(cat "$case_dir/stderr")"
  elif ! grep -qx 'POST https://api.agentsfleet.net/v1/auth/identity-events/clerk' "$case_dir/calls.log"; then
    bad "$name" "the event did not go to the production API: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -qx 'read op://ZMB_CD_PROD/clerk-prod/webhook-secret' "$case_dir/op.log" ||
    grep -q 'ZMB_CD_DEV\|clerk-dev' "$case_dir/op.log"; then
    bad "$name" "the vault reads are not the production ones: $(paste -sd '|' "$case_dir/op.log")"
  else
    ok "$name"
  fi
}

test_should_send_the_clerk_user_as_a_signed_user_created_event
test_should_clear_the_tenant_then_merge_held_and_platform_scopes
test_should_keep_both_secrets_out_of_output_and_process_arguments
test_should_accept_a_replay_that_opens_no_new_account
test_should_accept_a_primary_address_that_differs_only_in_case
test_should_merge_an_array_scope_claim_without_duplicates
test_should_target_the_production_api_and_vault_on_prod

finish
