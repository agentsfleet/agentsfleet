#!/usr/bin/env bash
set -euo pipefail
case "${ENV:-}" in dev|prod) ;; *) echo 'Set ENV=dev or prod' >&2; exit 2 ;; esac
case "${ACTION:-}" in
  check|diff|verify) ;;
  apply)
    [[ "${ALLOW_CONNECTOR_CATALOGUE_WRITES:-}" = 1 && "${CONNECTOR_APPROVAL:-}" =~ ^[0-9a-f]{64}$ ]] || {
      echo 'Apply requires write approval and the reviewed CONNECTOR_APPROVAL digest' >&2; exit 2;
    }
    if [[ "$ENV" = prod ]]; then
      read -r -p 'Type prod to publish the reviewed catalogue: ' confirmation
      [[ "$confirmation" = prod ]] || exit 2
    fi ;;
  *) echo 'Set ACTION=check, diff, apply or verify' >&2; exit 2 ;;
esac
# Reuse the same gated migrator lookup as model priming.
# shellcheck source=../model_catalogue/lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/../model_catalogue/lib.sh"
catalogue_export_database_url
cd "$(catalogue_repo_root)"
bun scripts/connector-catalogue/command.ts "$ACTION"
if [[ "$ACTION" = apply ]]; then bun scripts/connector-catalogue/command.ts verify; fi
