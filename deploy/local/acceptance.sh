#!/usr/bin/env bash
# Local deployment only; build ordering and suite recipes belong to Make.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/local-dev.sh
source deploy/local/bootstrap.sh
dev_state

action="${1:-all}"
case "$action" in all|e2e|cli|execution) ;; *) dev_fail 'expected e2e, cli or execution (default: all)' ;; esac
source deploy/local/linux.sh
acceptance_adapter
export LOCAL_DEV_ENV_FILE="${AGENTSFLEET_LOCAL_ACCEPTANCE_ENV_FILE:-$DEV_STATE/acceptance.env}"
dev_lock "$DEV_STATE/acceptance.lock"
set -a
if [ -f "$HOME/.config/agentsfleet/.env" ]; then source "$HOME/.config/agentsfleet/.env"; fi
if [ -n "${AGENTSFLEET_UI_ENV_FILE:-}" ]; then source "$AGENTSFLEET_UI_ENV_FILE"; fi
if [ -n "${AGENTSFLEET_RUSTD_ENV_FILE:-}" ]; then source "$AGENTSFLEET_RUSTD_ENV_FILE"; fi
acceptance_environment
source "$LOCAL_DEV_ENV_FILE"
set +a
model_bootstrap_key="${ANTHROPIC_API_KEY:-}"
decision_bootstrap_key="${TYPESAFE_API_KEY:-}"
parallel_bootstrap_key="${PARALLEL_API_KEY:-}"
exa_bootstrap_key="${EXA_API_KEY:-}"
unset OPENROUTER_API_KEY FIREWORKS_API_KEY ANTHROPIC_API_KEY TYPESAFE_API_KEY PARALLEL_API_KEY EXA_API_KEY
case "${NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY:-}" in pk_test_*) ;; *) dev_fail 'local acceptance requires development Clerk credentials' ;; esac
: "${CLERK_SECRET_KEY:?development Clerk secret is required}"
acceptance_adapter_build
: "${ACCEPTANCE_LOCAL_TOOLBOX_DIR:?signed Linux toolbox directory is required}"
: "${ACCEPTANCE_LOCAL_RUNNER_RECORD:?local runner registration file is required}"

ui_pid=""
cleanup() {
  local status=$?
  if [ -n "$ui_pid" ]; then
    if kill -0 "$ui_pid" 2>/dev/null; then kill -TERM "$ui_pid"; fi
    wait "$ui_pid" || true
  fi
  if [ -n "${LOCAL_ACCEPTANCE_CA:-}" ]; then acceptance_untrust_certificate "$LOCAL_ACCEPTANCE_CA" || status=$?; fi
  if acceptance_adapter_cleanup; then
    acceptance_ci_checkpoint_cleanup || status=$?
  else
    status=$?
  fi
  rm -- "$DEV_LOCK" || status=$?
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

export LOCAL_ACCEPTANCE_STATE="$DEV_STATE/acceptance"
export LOCAL_ACCEPTANCE_UI_PORT="${ACCEPTANCE_LOCAL_UI_PORT:-$((DEV_PORT + 9000))}"
export LOCAL_ACCEPTANCE_TLS_PORT="${ACCEPTANCE_LOCAL_TLS_PORT:-$((DEV_PORT + 10000))}"
export LOCAL_ACCEPTANCE_UI_TLS_PORT="${ACCEPTANCE_LOCAL_UI_TLS_PORT:-$((DEV_PORT + 10001))}"
export LOCAL_ACCEPTANCE_RUNNER_STREAM_PORT="${ACCEPTANCE_LOCAL_RUNNER_STREAM_PORT:-$((DEV_PORT + 10003))}"
export LOCAL_ACCEPTANCE_CA="$LOCAL_ACCEPTANCE_STATE/runner-stream/ca.pem"
export NEXT_PUBLIC_API_URL="https://localhost:$LOCAL_ACCEPTANCE_TLS_PORT"
export APP_URL="https://localhost:$LOCAL_ACCEPTANCE_UI_TLS_PORT"
export NEXT_PUBLIC_APP_URL="$APP_URL"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$DEV_SHARED/build}"
mkdir -p "$LOCAL_ACCEPTANCE_STATE"
acceptance_machine
acceptance_toolbox
if [ ! -f "$LOCAL_ACCEPTANCE_STATE/audit-token" ]; then openssl rand -hex 32 >"$LOCAL_ACCEPTANCE_STATE/audit-token"; fi
export AGENTSFLEET_E2E_AUDIT=1 AGENTSFLEET_E2E_AUDIT_TOKEN
AGENTSFLEET_E2E_AUDIT_TOKEN="$(cat "$LOCAL_ACCEPTANCE_STATE/audit-token")"

start_dashboard() {
  local deadline next
  next="$DEV_ROOT/ui/packages/app/node_modules/next/dist/bin/next"
  bun "$next" start "$DEV_ROOT/ui/packages/app" --hostname localhost --port "$LOCAL_ACCEPTANCE_UI_PORT" >"$LOCAL_ACCEPTANCE_STATE/app.log" 2>&1 &
  ui_pid=$!
  deadline=$(( $(date +%s) + DEV_READY_SECONDS ))
  until [ "$(lsof -nP -a -p "$ui_pid" -iTCP:"$LOCAL_ACCEPTANCE_UI_PORT" -sTCP:LISTEN -t 2>/dev/null)" = "$ui_pid" ] && \
    curl --silent --fail --max-time 2 "http://localhost:$LOCAL_ACCEPTANCE_UI_PORT/sign-in" >/dev/null; do
    kill -0 "$ui_pid" 2>/dev/null || dev_fail "dashboard refused boot; read $LOCAL_ACCEPTANCE_STATE/app.log"
    [ "$(date +%s)" -lt "$deadline" ] || dev_fail "dashboard readiness timed out; read $LOCAL_ACCEPTANCE_STATE/app.log"
    sleep 0.2
  done
}

make --no-print-directory acceptance-build
export LOCAL_DEV_BINARY="$DEV_ROOT/dist/acceptance/agentsfleetd"
# Caddy issues the local leaf before the daemon's mandatory native TLS preflight.
mkdir -p "$LOCAL_ACCEPTANCE_STATE/caddy-data" "$LOCAL_ACCEPTANCE_STATE/caddy-config"
acceptance_proxy_config
acceptance_proxy up --detach --wait
acceptance_runner_stream_identity
acceptance_daemon_environment
export LOCAL_ACCEPTANCE_BOOTSTRAP_ENV_FILE="$LOCAL_DEV_ENV_FILE"
export LOCAL_DEV_ENV_FILE="$LOCAL_ACCEPTANCE_STATE/daemon.env"
[ ! -L "$LOCAL_ACCEPTANCE_STATE/ci-checkpoints.toml" ] || dev_fail 'CI checkpoint config cannot be a symlink'
make --no-print-directory _ensure-local-daemon
if [ -z "${PLATFORM_ADMIN_WORKSPACE_ID:-}" ] || { [ -n "${ACCEPTANCE_CI_CHECKPOINT_VAULT:-}" ] && [ ! -f "$LOCAL_ACCEPTANCE_STATE/ci-checkpoints.toml" ]; }; then
  acceptance_platform
  set -a
  source "$LOCAL_ACCEPTANCE_BOOTSTRAP_ENV_FILE"
  set +a
  # Restart the daemon so it recognizes the system workspace and ci-checkpoints.toml before seeding platform keys.
  make --no-print-directory _ensure-local-daemon
fi
# The daemon offers only the apps its database lists, and the platform setup checks that one is ready.
make --no-print-directory seed-apps APPLY=1
acceptance_platform
unset parallel_bootstrap_key exa_bootstrap_key
# The platform workspace and its credential bags now exist.
make --no-print-directory _ensure-local-daemon
export ACCEPTANCE_RUNNER_TOKEN
ACCEPTANCE_RUNNER_TOKEN="$(bun -e '
const {runner_token: token} = await Bun.file(Bun.argv[1]).json();
if (typeof token !== "string" || !/^[!-~]{1,4096}$/.test(token))
  throw new Error("local acceptance: invalid runner token in private registration file");
process.stdout.write(token);
' "$ACCEPTANCE_LOCAL_RUNNER_RECORD")"
deadline=$(( $(date +%s) + DEV_READY_SECONDS ))
until curl --silent --fail --max-time 2 --cacert "$LOCAL_ACCEPTANCE_CA" "https://localhost:$LOCAL_ACCEPTANCE_TLS_PORT/readyz" >/dev/null; do
  [ "$(date +%s)" -lt "$deadline" ] || dev_fail 'Caddy HTTPS readiness timed out; inspect docker compose logs'
  sleep 0.2
done
acceptance_trust_certificate "$LOCAL_ACCEPTANCE_CA"
if [ -n "${NODE_EXTRA_CA_CERTS:-}" ]; then
  cat "$NODE_EXTRA_CA_CERTS" "$LOCAL_ACCEPTANCE_CA" >"$LOCAL_ACCEPTANCE_STATE/client-ca.pem"
else
  cp "$LOCAL_ACCEPTANCE_CA" "$LOCAL_ACCEPTANCE_STATE/client-ca.pem"
fi
export NODE_EXTRA_CA_CERTS="$LOCAL_ACCEPTANCE_STATE/client-ca.pem"
start_dashboard
printf 'AGENTSFLEET_API_URL=https://localhost:%s\nAGENTSFLEET_RUNNER_TOKEN=%s\nSSL_CERT_FILE=/var/lib/agentsfleet-runner/ca.pem\n' \
  "$LOCAL_ACCEPTANCE_TLS_PORT" "$ACCEPTANCE_RUNNER_TOKEN" >"$LOCAL_ACCEPTANCE_STATE/runner.env"
acceptance_runner_stream_environment >>"$LOCAL_ACCEPTANCE_STATE/runner.env"
runner_started=$(( $(date +%s) - 1 ))
start_runner
# The suites' preflight needs a runner that has beaten since it started; until
# then `last_seen_at` is the never-seen epoch. The token travels on stdin.
deadline=$(( $(date +%s) + DEV_READY_SECONDS ))
until printf 'header = "Authorization: Bearer %s"\n' "$ACCEPTANCE_RUNNER_TOKEN" |
  curl --silent --fail --max-time 2 --config - --cacert "$LOCAL_ACCEPTANCE_CA" \
    "https://localhost:$LOCAL_ACCEPTANCE_TLS_PORT/v1/runners/me" | jq -e --argjson since "$runner_started" '(.last_seen_at | sub("\\.[0-9]+"; "") | fromdateiso8601) >= $since' >/dev/null; do
  [ "$(date +%s)" -lt "$deadline" ] || dev_fail "the acceptance runner never reported in; read $LOCAL_ACCEPTANCE_STATE/runner.log"
  sleep 0.5
done

export BASE_URL="https://localhost:$LOCAL_ACCEPTANCE_UI_TLS_PORT"
export NEXT_PUBLIC_API_URL="https://localhost:$LOCAL_ACCEPTANCE_TLS_PORT"
export AGENTSFLEET_ACCEPTANCE_TARGET="$NEXT_PUBLIC_API_URL" AGENTSFLEET_ACCEPTANCE_DASHBOARD_URL="$BASE_URL"
export AGENTSFLEET_ACCEPTANCE_LOGIN_HANDSHAKE=1 CLERK_PUBLISHABLE_KEY="$NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY"
export AUTH_E2E_REGULAR_EMAIL="${AUTH_E2E_REGULAR_EMAIL:-regular-fixture@e2e.agentsfleet.net}"
export AUTH_E2E_ADMIN_EMAIL="${AUTH_E2E_ADMIN_EMAIL:-admin-fixture@e2e.agentsfleet.net}"
targets=("acceptance-$action")
if [ "$action" = all ]; then targets=(acceptance-e2e acceptance-cli); fi
# Every suite runs, so one red suite never hides the other's result.
suites_status=0
for target in "${targets[@]}"; do
  make --no-print-directory "$target" || suites_status=$?
done
exit "$suites_status"
