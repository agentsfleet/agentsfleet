#!/usr/bin/env bash
# Publish apps.json to one environment. Running daemons serve the new list on the next request.
#
#   ENV=dev|prod         one environment per run
#   ACTION=diff|apply    diff prints what would change; apply prints it, then writes it
#   ALLOW_VAULT_READS=1  the database address comes from the vault
#   ALLOW_APP_WRITES=1   apply only; prod also asks for the typed word prod
#
# Exit: 0 success, 1 failure, 2 invalid input, refused before any vault read
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=playbooks/lib/common.sh
source "$SCRIPT_DIR/../../lib/common.sh"

refuse() {
  echo "❌ ERROR: $1" >&2
  exit 2
}

case "${ENV:-}" in
  dev) item="${VAULT_DEV:-ZMB_CD_DEV}/planetscale-dev" ;;
  prod) item="${VAULT_PROD:-ZMB_CD_PROD}/planetscale-prod" ;;
  *) refuse "ENV must be dev or prod" ;;
esac
case "${ACTION:-}" in
  diff) ;;
  apply) [ "${ALLOW_APP_WRITES:-0}" = 1 ] || refuse "apply needs ALLOW_APP_WRITES=1. Run ACTION=diff first and read it" ;;
  *) refuse "ACTION must be diff or apply" ;;
esac

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool bun
DATABASE_URL="$(op read "op://$item/migrator-connection-string")"
export DATABASE_URL

bun "$SCRIPT_DIR/seed.ts"
if [ "$ACTION" = apply ]; then
  playbooks_confirm_target "$ENV" "$ENV"
  bun "$SCRIPT_DIR/seed.ts" --apply
fi
echo "✅ apps $ACTION complete (env: $ENV)"
