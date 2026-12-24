#!/usr/bin/env bash
# Publish apps.json to one environment. Running daemons serve the new list on the next request.
#
#   ENV=dev|prod ACTION=diff|apply ALLOW_VAULT_READS=1 [ALLOW_APP_WRITES=1] ./00_gate.sh
set -euo pipefail

# shellcheck source=playbooks/lib/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../lib/common.sh"

playbooks_publish_list apps ALLOW_APP_WRITES
