#!/usr/bin/env bash
#
# Guards what the administrator identity replay refuses. Each case asserts
# what did NOT happen after the refusal: no vault read for an unknown
# environment, no event sent for an ambiguous or unproven user, no scope write
# for an account whose tenant never reached Clerk.

set -uo pipefail

# shellcheck source=playbooks/lib/admin_identity_replay_test_support.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/admin_identity_replay_test_support.sh"

test_should_require_prod_confirmation_before_clearing_tenant() {
  local name="should_require_prod_confirmation_before_clearing_tenant"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=prod <<<"dev")"
  if [ "$status" = "0" ]; then
    bad "$name" "expected refusal for wrong prod confirmation word, got exit 0"
  elif grep -q '^POST \|^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "the script mutated Clerk or replayed without prod confirmation: $(paste -sd '|' "$case_dir/calls.log")"
  else
    ok "$name"
  fi
}

test_should_refuse_an_unknown_environment_before_any_vault_read() {
  local name="should_refuse_an_unknown_environment_before_any_vault_read"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=staging)"
  if [ "$status" != "2" ]; then
    bad "$name" "expected exit 2 for ENV=staging, got $status"
  elif grep -q '^read ' "$case_dir/op.log"; then
    bad "$name" "the vault was read for an environment the script refuses"
  else
    ok "$name"
  fi
}

test_should_stop_when_the_clerk_key_cannot_be_read() {
  local name="should_stop_when_the_clerk_key_cannot_be_read"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}" OP_FAIL_SECRET_KEY=1)"
  if [ "$status" = "0" ]; then
    bad "$name" "expected a failure when op cannot read the Clerk key, got exit 0"
  elif [ -s "$case_dir/calls.log" ]; then
    bad "$name" "the script called out with no key: $(paste -sd '|' "$case_dir/calls.log")"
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
    bad "$name" "the script called out with no email: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q 'agentsfleet-admin/username is empty' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the empty field: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_send_a_person_with_no_clerk_user_to_sign_up_then_rerun() {
  local name="should_send_a_person_with_no_clerk_user_to_sign_up_then_rerun"
  local case_dir status
  case_dir="$(new_case "$name")"
  printf '[]\n' >"$case_dir/users.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif [ "$(wc -l <"$case_dir/calls.log" | tr -d ' ')" != "1" ]; then
    bad "$name" "the script went past the lookup: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q 'then run this again' "$case_dir/stderr"; then
    bad "$name" "the refusal does not say to rerun after signing up: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_refuse_when_two_clerk_users_share_the_email() {
  local name="should_refuse_when_two_clerk_users_share_the_email"
  local case_dir status one
  case_dir="$(new_case "$name")"
  one="$(user_json "$OLD_TENANT" '"fleet:admin"')"
  printf '[%s,%s]\n' "$one" "$one" >"$case_dir/users.json"
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif [ "$(wc -l <"$case_dir/calls.log" | tr -d ' ')" != "1" ]; then
    bad "$name" "the script went past the lookup: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q '^ERROR: 2 Clerk users' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the count: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_refuse_a_user_whose_address_is_unverified() {
  local name="should_refuse_a_user_whose_address_is_unverified"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/users.json" '.[0].email_addresses[0].verification.status = "unverified"'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 for an unverified address, got $status"
  elif [ "$(wc -l <"$case_dir/calls.log" | tr -d ' ')" != "1" ]; then
    bad "$name" "the script wrote or sent after the lookup: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q 'verified primary address' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the address rule: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

# The administrator's address is verified but secondary; another is primary.
test_should_refuse_a_user_whose_primary_address_is_another() {
  local name="should_refuse_a_user_whose_primary_address_is_another"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/users.json" '.[0].email_addresses += [{id: "idn_other",
    email_address: "other@example.test", verification: {status: "verified"}}]
    | .[0].primary_email_address_id = "idn_other"'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 for a secondary address, got $status"
  elif [ "$(wc -l <"$case_dir/calls.log" | tr -d ' ')" != "1" ]; then
    bad "$name" "the script wrote or sent after the lookup: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q 'verified primary address' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the address rule: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_refuse_a_webhook_secret_without_the_svix_prefix() {
  local name="should_refuse_a_webhook_secret_without_the_svix_prefix"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}" STUB_WEBHOOK_SECRET=not-a-svix-secret)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif grep -q '^POST \|^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "the script wrote or sent with an unusable secret"
  elif ! grep -q 'op://ZMB_CD_DEV/clerk-dev/webhook-secret is not a Svix secret' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the vault item: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_name_the_problem_code_when_the_route_refuses() {
  local name="should_name_the_problem_code_when_the_route_refuses"
  local case_dir status
  case_dir="$(new_case "$name")"
  printf '{"error_code":"UZ-WH-010","detail":"The signature does not match."}\n' >"$case_dir/answer.json"
  status="$(run_replay "$case_dir" "${approved[@]}" STUB_POST_STATUS=401)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif [ -e "$case_dir/metadata.json" ]; then
    bad "$name" "scopes were written although the route refused"
  elif ! grep -q 'answered 401, UZ-WH-010: The signature does not match.' "$case_dir/stderr" ||
    ! grep -q 'run this again' "$case_dir/stderr"; then
    bad "$name" "the refusal lacks the code or the rerun hint: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

# A proxy in front of the daemon answers with a page, not a problem document.
test_should_report_an_unreadable_body_when_the_route_fails() {
  local name="should_report_an_unreadable_body_when_the_route_fails"
  local case_dir status
  case_dir="$(new_case "$name")"
  printf '<html><body>502 Bad Gateway</body></html>\n' >"$case_dir/answer.json"
  status="$(run_replay "$case_dir" "${approved[@]}" STUB_POST_STATUS=502)"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1, got $status"
  elif [ -e "$case_dir/metadata.json" ]; then
    bad "$name" "scopes were written although the route failed"
  elif ! grep -q 'answered 502, an unreadable body$' "$case_dir/stderr" ||
    ! grep -q 'run this again' "$case_dir/stderr"; then
    bad "$name" "the refusal lacks the status or the rerun hint: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_stop_when_the_webhook_secret_cannot_be_read() {
  local name="should_stop_when_the_webhook_secret_cannot_be_read"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" "${approved[@]}" OP_FAIL_WEBHOOK_SECRET=1)"
  if [ "$status" = "0" ]; then
    bad "$name" "expected a failure when the webhook secret is unreadable, got exit 0"
  elif [ -s "$case_dir/calls.log" ]; then
    bad "$name" "the script called out without a webhook secret: $(paste -sd '|' "$case_dir/calls.log")"
  elif ! grep -q 'item not found' "$case_dir/stderr"; then
    bad "$name" "the vault's error was not shown: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

test_should_stop_when_the_clerk_user_has_no_string_id() {
  local name="should_stop_when_the_clerk_user_has_no_string_id"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/users.json" '.[0].id = 42'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" = "0" ]; then
    bad "$name" "expected a failure for a numeric user id, got exit 0"
  elif grep -q '^POST \|^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "the script wrote or sent for a user it could not name: $(paste -sd '|' "$case_dir/calls.log")"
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
  elif [ -e "$case_dir/metadata.json" ]; then
    bad "$name" "scopes were written although no account was confirmed"
  elif ! grep -q 'without a workspace_id' "$case_dir/stderr"; then
    bad "$name" "the refusal does not name the missing field: $(cat "$case_dir/stderr")"
  else
    ok "$name"
  fi
}

# The daemon answers 200 when Clerk refused its write-back, so after the clear
# an empty tenant is the only sign. A rerun (created:false) proves nothing else.
test_should_refuse_a_replay_whose_tenant_never_reached_clerk() {
  local name="should_refuse_a_replay_whose_tenant_never_reached_clerk"
  local case_dir status
  case_dir="$(new_case "$name")"
  edit_json "$case_dir/answer.json" '.created = false'
  edit_json "$case_dir/user_after.json" '.public_metadata |= del(.tenant_id)'
  status="$(run_replay "$case_dir" "${approved[@]}")"
  if [ "$status" != "1" ]; then
    bad "$name" "expected exit 1 with no tenant in Clerk, got $status"
  elif [ -e "$case_dir/metadata.json" ]; then
    bad "$name" "scopes were written for an account whose tenant did not reach Clerk"
  elif ! grep -q 'did not reach Clerk' "$case_dir/stderr" ||
    ! grep -q 'run this again' "$case_dir/stderr"; then
    bad "$name" "the refusal lacks the cause or the rerun hint: $(cat "$case_dir/stderr")"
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

test_should_require_prod_confirmation_before_clearing_tenant() {
  local name="should_require_prod_confirmation_before_clearing_tenant"
  local case_dir status
  case_dir="$(new_case "$name")"
  status="$(run_replay "$case_dir" ENV=prod <<<"dev")"
  if [ "$status" = "0" ]; then
    bad "$name" "expected refusal for wrong prod confirmation word, got exit 0"
  elif grep -q '^POST \|^PATCH ' "$case_dir/calls.log"; then
    bad "$name" "the script mutated Clerk or replayed without prod confirmation: $(paste -sd '|' "$case_dir/calls.log")"
  else
    ok "$name"
  fi
}

test_should_refuse_an_unknown_environment_before_any_vault_read
test_should_require_prod_confirmation_before_clearing_tenant
test_should_stop_when_the_clerk_key_cannot_be_read
test_should_refuse_an_empty_admin_email_before_calling_clerk
test_should_send_a_person_with_no_clerk_user_to_sign_up_then_rerun
test_should_refuse_when_two_clerk_users_share_the_email
test_should_refuse_a_user_whose_address_is_unverified
test_should_refuse_a_user_whose_primary_address_is_another
test_should_refuse_a_webhook_secret_without_the_svix_prefix
test_should_name_the_problem_code_when_the_route_refuses
test_should_report_an_unreadable_body_when_the_route_fails
test_should_stop_when_the_webhook_secret_cannot_be_read
test_should_stop_when_the_clerk_user_has_no_string_id
test_should_refuse_an_answer_without_a_workspace
test_should_refuse_a_replay_whose_tenant_never_reached_clerk
test_should_refuse_when_clerk_drops_a_platform_scope

finish
