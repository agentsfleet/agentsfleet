#!/usr/bin/env bash
# The gate refuses before it reads the vault, and writes only what was approved.
# `op` and `bun` are stubs that record their calls, so no case reaches a vault or a database.
set -uo pipefail

gate="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/00_gate.sh"
work_dir="$(mktemp -d)" && trap 'rm -rf -- "$work_dir"' EXIT
cat >"$work_dir/op" <<'STUB'
#!/usr/bin/env bash
address=postgres://user:sentinel@host/db
if [ "${0##*/} $1" = "op read" ]; then printf '%s ' "${2#*//}" >>"$CALLS"; echo "$address"; fi
if [ "${0##*/} ${DATABASE_URL:-}" = "bun $address" ]; then printf '%s ' "${@##*/}" >>"$CALLS"; fi
STUB
chmod +x "$work_dir/op" && ln -s op "$work_dir/bun"
dev="ZMB_CD_DEV/planetscale-dev/migrator-connection-string seed.ts "
prod="ZMB_CD_PROD/planetscale-prod/migrator-connection-string seed.ts "
failed=0

# check <what it proves> <exit code> <calls> <typed line> <VAR=value...>
check() {
  local name="$1" want="$2 $3" typed="$4" status=0 output got
  shift 4
  : >"$work_dir/calls"
  output="$(env -i PATH="$work_dir:/usr/bin:/bin" CALLS="$work_dir/calls" "$@" bash "$gate" 2>&1 <<<"$typed")" || status=$?
  got="$status $(cat "$work_dir/calls")"
  if [ "$got" = "$want" ] && [[ "$output" != *sentinel* ]]; then echo "  ✓ $name"; return; fi
  echo "  ✗ $name: wanted '$want', got '$got': $output" >&2
  failed=1
}

check "takes one environment per run" 2 "" "" ENV=all ACTION=diff ALLOW_VAULT_READS=1
check "needs a known action" 2 "" "" ENV=dev ACTION=verify ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1
check "needs approval to write" 2 "" "" ENV=dev ACTION=apply ALLOW_VAULT_READS=1
check "needs approval to read the vault" 1 "" "" ENV=dev ACTION=diff
check "diff writes nothing, even with approval" 0 "$dev" "" ENV=dev ACTION=diff ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1
check "apply writes on dev with no prompt" 0 "${dev}seed.ts --apply " "" ENV=dev ACTION=apply ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1
check "apply on prod writes nothing after the wrong word" 1 "$prod" dev ENV=prod ACTION=apply ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1
check "apply on prod writes after the word prod" 0 "${prod}seed.ts --apply " prod ENV=prod ACTION=apply ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1
exit "$failed"
