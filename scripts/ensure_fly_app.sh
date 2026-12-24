#!/usr/bin/env bash
# Create a Fly app, or deploy it and wait until enough machines are healthy.
#
#     scripts/ensure_fly_app.sh --create-only <app>
#     scripts/ensure_fly_app.sh <app> <build-context-dir> <machine-count>
#
# A caller creates the app, sets its secrets, then deploys it: `flyctl secrets
# set` fails on an app that does not exist, and an app deployed without its
# secrets never passes its health check.
set -euo pipefail

if [ "$1" = "--create-only" ]; then
  app="$2"
  if flyctl status --app "$app" >/dev/null 2>&1; then
    printf '%s already exists\n' "$app"
    exit 0
  fi
  # No default: development and production are separate Fly organisations, and
  # Fly creates an app in the wrong one without an error.
  : "${FLY_ORG:?must name the Fly organisation to create $app in}"
  printf '%s does not exist, creating it in %s\n' "$app" "$FLY_ORG"
  flyctl apps create "$app" --org "$FLY_ORG"
  exit 0
fi

app="$1" context_dir="$2" desired="$3"

# --ha=false: a first deploy otherwise adds a stopped standby, which `scale
# count` counts, so a two-node NATS cluster came up with one node running.
flyctl deploy "$context_dir" --app "$app" --wait-timeout 60 --ha=false
flyctl scale count "$desired" --app "$app" --yes

# Ready means its health checks pass. Fly says `started` before the app inside
# listens, and a daemon pointed at a collector that early loses its telemetry.
# A machine with no checks proves nothing, so it is not ready.
for attempt in {1..12}; do
  machines="$(flyctl machine list --app "$app" --json 2>/dev/null || echo '[]')"
  started="$(jq '[.[] | select(.state == "started")] | length' <<<"$machines")"
  ready="$(jq '[.[] | select(.state == "started")
    | select(.checks // [] | length > 0 and all(.status == "passing"))] | length' <<<"$machines")"
  printf '%s (attempt %s/12): %s started, %s passing health checks, want %s\n' \
    "$app" "$attempt" "$started" "$ready" "$desired"
  if [ "$ready" -ge "$desired" ]; then
    # The image is deployed by tag, so this line is the only record of which
    # build a deploy ran.
    printf 'deployed image: '
    flyctl image show --app "$app" --json 2>/dev/null \
      | jq -r '.[0].Digest // .Digest // "unknown"' 2>/dev/null \
      || printf 'unknown\n'
    exit 0
  fi
  sleep 5
done

printf '%s never had %s healthy machines (%s started, %s passing health checks)\n' \
  "$app" "$desired" "$started" "$ready" >&2
exit 1
