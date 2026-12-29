#!/usr/bin/env bash

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly GATE="$SCRIPT_DIR/00_gate.sh"
readonly APPLY="$SCRIPT_DIR/03_planetscale_apply.sh"
readonly VERIFY="$SCRIPT_DIR/04_verify.sh"
readonly INVENTORY="$SCRIPT_DIR/01_egress_inventory.sh"

passed=0
failed=0
work_dir="$(mktemp -d)"
stub_dir="$work_dir/bin"
calls="$work_dir/calls"
mkdir -p "$stub_dir"
trap 'rm -rf "$work_dir"' EXIT

ok() { printf 'ok   %s\n' "$1"; passed=$((passed + 1)); }
bad() { printf 'FAIL %s\n       %s\n' "$1" "$2" >&2; failed=$((failed + 1)); }

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
printf 'op %s\n' "$*" >>"$CALLS"
case "${1:-}" in
  whoami) printf 'stub-user\n' ;;
  read)
    case "${2:-}" in
      */fly-egress-ips/cidrs) printf '["203.0.113.10/32"]\n' ;;
      */fly-egress-ips/updated-at)
        printf '%s\n' "${EGRESS_UPDATED_AT:-2026-07-31T10:00:00Z}"
        ;;
      */organization) printf 'agentsfleet\n' ;;
      */database) printf 'agentsfleet-dev\n' ;;
      */service-token) printf 'planet-secret\n' ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
STUB

cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$CALLS"
method=GET
url="${*: -1}"
previous=""
for argument in "$@"; do
  if [ "$previous" = "--request" ]; then method="$argument"; fi
  previous="$argument"
done

case "$url" in
  *api.planetscale.com/v1*)
    case "$method/${PLANETSCALE_LIST_MODE:-empty}" in
      GET/empty) printf '{"next_page":null,"data":[]}\n' ;;
      GET/drift)
        printf '{"next_page":null,"data":[{"id":"entry-1","schema":"","role":"","cidrs":["198.51.100.1/32"]}]}\n'
        ;;
      GET/same|GET/verify)
        printf '{"next_page":null,"data":[{"id":"entry-1","schema":"","role":"","cidrs":["203.0.113.10/32"]}]}\n'
        ;;
      GET/paginated)
        if [[ "$url" == *'page=1&per_page=100' ]]; then
          printf '{"next_page":2,"data":[{"id":"scoped-entry","schema":"app","role":"","cidrs":["198.51.100.1/32"]}]}\n'
        else
          printf '{"next_page":null,"data":[{"id":"entry-1","schema":"","role":"","cidrs":["203.0.113.10/32"]}]}\n'
        fi
        ;;
      POST/*|PATCH/*)
        printf '{"id":"entry-1","schema":"","role":"","cidrs":["203.0.113.10/32"]}\n'
        ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
STUB

chmod +x "$stub_dir/op" "$stub_dir/curl"

run_script() {
  : >"$calls"
  env \
    PATH="$stub_dir:$PATH" \
    CALLS="$calls" \
    ENV=dev \
    PLAYBOOKS_NOW=2026-07-31T12:00:00Z \
    "$@" 2>&1
}

test_should_create_missing_planetscale_entry() {
  local name="test_should_create_missing_planetscale_entry"
  local output status=0
  output="$(run_script PLANETSCALE_LIST_MODE=empty bash "$APPLY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -q -- '--request POST' "$calls"; then
    bad "$name" "create request was not sent"
  elif grep -Eq 'planet-secret' "$calls"; then
    bad "$name" "a management credential appeared in process arguments"
  else
    ok "$name"
  fi
}

test_should_update_drifted_planetscale_entry() {
  local name="test_should_update_drifted_planetscale_entry"
  local output status=0
  output="$(run_script PLANETSCALE_LIST_MODE=drift bash "$APPLY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -q -- '--request PATCH' "$calls"; then
    bad "$name" "update request was not sent"
  else
    ok "$name"
  fi
}

test_should_find_planetscale_entry_on_later_page() {
  local name="test_should_find_planetscale_entry_on_later_page"
  local output status=0
  output="$(run_script PLANETSCALE_LIST_MODE=paginated bash "$APPLY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -Eq 'page=2&per_page=100' "$calls"; then
    bad "$name" "apply did not request the second PlanetScale page"
  elif grep -Eq -- '--request (POST|PATCH)' "$calls"; then
    bad "$name" "apply mutated an entry that exists on a later page"
    return
  fi
  status=0
  output="$(run_script PLANETSCALE_LIST_MODE=paginated bash "$VERIFY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -Eq 'page=2&per_page=100' "$calls"; then
    bad "$name" "verify did not request the second PlanetScale page"
  else
    ok "$name"
  fi
}

# One provider, since M196. The datastore's half went with the hosted store:
# a self-hosted cluster on 6PN has no public endpoint to allowlist and no
# management API to attest against.
test_should_verify_the_planetscale_provider() {
  local name="test_should_verify_the_planetscale_provider"
  local output status=0
  output="$(run_script PLANETSCALE_LIST_MODE=verify bash "$VERIFY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif [[ "$output" != *"PASS: development PlanetScale IP restrictions"* ]]; then
    bad "$name" "$output"
  elif grep -Eq 'planet-secret' "$calls"; then
    bad "$name" "a management credential appeared in process arguments"
  else
    ok "$name"
  fi
}

test_should_reject_stale_egress_inventory() {
  local name="test_should_reject_stale_egress_inventory"
  local output status=0
  output="$(run_script \
    EGRESS_UPDATED_AT=2026-06-01T00:00:00Z \
    bash "$INVENTORY")" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "stale inventory passed"
  else
    ok "$name"
  fi
}

test_should_ignore_ambient_provider_endpoint_overrides() {
  local name="test_should_ignore_ambient_provider_endpoint_overrides"
  local output status=0
  output="$(run_script \
    PLANETSCALE_LIST_MODE=empty \
    PLANETSCALE_API_BASE=https://attacker.example \
    bash "$APPLY")" || status=$?
  if [ "$status" -ne 0 ] || grep -Eq attacker.example "$calls" ||
    ! grep -Eq api.planetscale.com "$calls"; then
    bad "$name" "apply used the ambient endpoint: $output"
    return
  fi
  status=0
  output="$(run_script \
    PLANETSCALE_LIST_MODE=verify \
    PLANETSCALE_API_BASE=https://attacker.example \
    bash "$VERIFY")" || status=$?
  if [ "$status" -ne 0 ] || grep -Eq attacker.example "$calls" ||
    ! grep -Eq api.planetscale.com "$calls"; then
    bad "$name" "verify used the ambient endpoint: $output"
  else
    ok "$name"
  fi
}

test_should_refuse_apply_without_explicit_dev_or_prod() {
  local name="test_should_refuse_apply_without_explicit_dev_or_prod"
  local env_value output status
  for env_value in "" "all" "staging"; do
    status=0
    : >"$calls"
    if [ -z "$env_value" ]; then
      output="$(env -u ENV PATH="${stub_dir}:$PATH" CALLS="$calls" PLAYBOOKS_NOW=2026-07-31T12:00:00Z bash "$APPLY" 2>&1)" || status=$?
    else
      output="$(env PATH="${stub_dir}:$PATH" CALLS="$calls" ENV="$env_value" PLAYBOOKS_NOW=2026-07-31T12:00:00Z bash "$APPLY" 2>&1)" || status=$?
    fi
    if [ "$status" -ne 2 ] || [ -s "$calls" ]; then
      bad "$name" "apply ENV='$env_value' exited $status (calls: $(wc -l <"$calls" | tr -d ' ')): $output"
      return
    fi

    status=0
    : >"$calls"
    if [ -z "$env_value" ]; then
      output="$(env -u ENV PATH="${stub_dir}:$PATH" CALLS="$calls" ACTION=apply PLAYBOOKS_NOW=2026-07-31T12:00:00Z bash "$GATE" 2>&1)" || status=$?
    else
      output="$(env PATH="${stub_dir}:$PATH" CALLS="$calls" ACTION=apply ENV="$env_value" PLAYBOOKS_NOW=2026-07-31T12:00:00Z bash "$GATE" 2>&1)" || status=$?
    fi
    if [ "$status" -ne 2 ] || [ -s "$calls" ]; then
      bad "$name" "gate ACTION=apply ENV='$env_value' exited $status (calls: $(wc -l <"$calls" | tr -d ' ')): $output"
      return
    fi
  done
  ok "$name"
}

test_should_require_prod_confirmation_on_planetscale_apply() {
  local name="test_should_require_prod_confirmation_on_planetscale_apply"
  local output status=0
  output="$(run_script ENV=prod PLANETSCALE_LIST_MODE=empty bash "$APPLY" <<<"dev")" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ]; then
    bad "$name" "prod apply accepted wrong confirmation word: $output"
    return
  fi

  status=0
  output="$(run_script ENV=prod PLANETSCALE_LIST_MODE=empty bash "$APPLY" </dev/null)" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ]; then
    bad "$name" "prod apply proceeded without confirmation: $output"
    return
  fi

  status=0
  output="$(run_script ENV=prod PLANETSCALE_LIST_MODE=empty bash "$APPLY" <<<"prod")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "prod apply failed with confirmation: $output"
  elif ! grep -q 'planetscale-prod' "$calls" || grep -q 'planetscale-dev' "$calls"; then
    bad "$name" "prod apply did not target planetscale-prod exclusively"
  else
    ok "$name"
  fi
}

test_should_create_missing_planetscale_entry
test_should_update_drifted_planetscale_entry
test_should_find_planetscale_entry_on_later_page
test_should_verify_the_planetscale_provider
test_should_reject_stale_egress_inventory
test_should_ignore_ambient_provider_endpoint_overrides
test_should_refuse_apply_without_explicit_dev_or_prod
test_should_require_prod_confirmation_on_planetscale_apply

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
