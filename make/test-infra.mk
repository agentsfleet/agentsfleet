.PHONY: _ensure-test-infra _reset-test-db

# The first host port of Postgres, the API and NATS. A primary checkout (CI)
# keeps 5432/7006/4222, which CI's connection strings name. A linked worktree,
# whose git folder is not the shared one, hashes its Compose project name into
# one of 750 slots of 16 ports, so two worktrees can run the lane at once. The
# slots fill 20000-31999, below the ports Linux (from 32768) and macOS (from
# 49152) hand out. Two worktrees in one slot fail to bind; rename one's folder.
# Exported, never written to `.env`: CI's container runs as root, so the host
# could not read the file. `?=` so an override wins.
TEST_INFRA_PORTS := $(shell set -- $$(git rev-parse --git-dir --git-common-dir 2>/dev/null); \
  [ "$$1" = "$$2" ] || { \
  hash=$$(printf '%s' "$${COMPOSE_PROJECT_NAME:-$(notdir $(CURDIR))}" | git hash-object --stdin | cut -c1-6); \
  base=$$(( 20000 + 0x$$hash % 750 * 16 )); \
  echo $$base $$(( base + 8 )) $$(( base + 12 )); })
AGENTSFLEET_PG_HOST_PORT  ?= $(or $(word 1,$(TEST_INFRA_PORTS)),5432)
# The daemon container's API port, in the mailpit service's namespace.
AGENTSFLEET_API_HOST_PORT ?= $(or $(word 2,$(TEST_INFRA_PORTS)),7006)
export AGENTSFLEET_PG_HOST_PORT
export AGENTSFLEET_API_HOST_PORT
# Mailpit SMTP and web, the next two ports in this worktree's slot.
# Every `$(shell …)` default below is simply expanded, under an `origin` guard
# so an override still wins as `?=` lets it. An exported recursive one reruns
# its shell each time it is read, and make 4.4 reads every exported variable
# into the environment of each `$(shell)` it spawns, so the coverage recipe's
# manifest lookups cost the daemon shard 159,280 shells, and CI 133 s, before
# its first line; simply expanded, 64.
ifeq ($(origin AGENTSFLEET_MAILPIT_SMTP_PORT),undefined)
AGENTSFLEET_MAILPIT_SMTP_PORT := $(shell echo $$(( $(AGENTSFLEET_API_HOST_PORT) + 1 )))
endif
ifeq ($(origin AGENTSFLEET_MAILPIT_UI_PORT),undefined)
AGENTSFLEET_MAILPIT_UI_PORT := $(shell echo $$(( $(AGENTSFLEET_API_HOST_PORT) + 2 )))
endif
export AGENTSFLEET_MAILPIT_SMTP_PORT AGENTSFLEET_MAILPIT_UI_PORT
# Rauthy, the next port. Its keys come from the checkout's path, so no secret is
# committed and a container that outlives a run still opens its own data.
ifeq ($(origin AGENTSFLEET_RAUTHY_PORT),undefined)
AGENTSFLEET_RAUTHY_PORT := $(shell echo $$(( $(AGENTSFLEET_API_HOST_PORT) + 3 )))
endif
ifeq ($(origin AGENTSFLEET_RAUTHY_SEED),undefined)
AGENTSFLEET_RAUTHY_SEED := $(shell printf '%s' '$(CURDIR)' | git hash-object --stdin)
endif
export AGENTSFLEET_RAUTHY_PORT AGENTSFLEET_RAUTHY_SEED

# The services the suites read, by these exact names: `?=` so the environment
# wins, `export` so a test reads what this file defines. The one service with
# no local stand-in is defined nowhere here: the Linux-only recovery drill
# (af_e2e `test_integration_recovery_process`) checkpoints into the CI R2 bucket and reads
# AGENTSFLEET_R2_CI_ACCOUNT_ID, _BUCKET, _ACCESS_KEY_ID and _SECRET_ACCESS_KEY
# from the environment, the fields of the development vault item
# `cloudflare-r2-ci`; CI's kernel job loads them, and the drill fails naming
# any that are unset.
# sslmode=disable is in the default because local Postgres has no TLS; a hosted
# URL from the environment keeps its own. 127.0.0.1, not `localhost`: on macOS
# the name cost up to 6 s per connect against a 5 s budget.
TEST_DATABASE_URL ?= postgres://agentsfleet:agentsfleet@127.0.0.1:$(AGENTSFLEET_PG_HOST_PORT)/agentsfleetdb?sslmode=disable
# The API pool's login, as production's: a member of `api_runtime` only, so a
# missing grant fails here as it would deployed. `_migrate-test-db` creates it.
TEST_DATABASE_API_LOGIN := agentsfleet_api
TEST_DATABASE_URL_API ?= postgres://$(TEST_DATABASE_API_LOGIN):$(TEST_DATABASE_API_LOGIN)@127.0.0.1:$(AGENTSFLEET_PG_HOST_PORT)/agentsfleetdb?sslmode=disable
export TEST_DATABASE_URL TEST_DATABASE_URL_API

# Three core NATS nodes advertise nothing, so clients take every node as a seed
# and a test that stops one reconnects to a peer.
AGENTSFLEET_NATS_BASE_PORT ?= $(or $(word 3,$(TEST_INFRA_PORTS)),4222)
ifeq ($(origin AGENTSFLEET_NATS_PORT_2),undefined)
AGENTSFLEET_NATS_PORT_2 := $(shell echo $$(( $(AGENTSFLEET_NATS_BASE_PORT) + 1 )))
endif
ifeq ($(origin AGENTSFLEET_NATS_PORT_3),undefined)
AGENTSFLEET_NATS_PORT_3 := $(shell echo $$(( $(AGENTSFLEET_NATS_BASE_PORT) + 2 )))
endif
export AGENTSFLEET_NATS_BASE_PORT AGENTSFLEET_NATS_PORT_2 AGENTSFLEET_NATS_PORT_3
TEST_NATS_URL ?= nats://agentsfleet:agentsfleet@127.0.0.1:$(AGENTSFLEET_NATS_BASE_PORT),nats://agentsfleet:agentsfleet@127.0.0.1:$(AGENTSFLEET_NATS_PORT_2),nats://agentsfleet:agentsfleet@127.0.0.1:$(AGENTSFLEET_NATS_PORT_3)
# How the exclusive lane stops and restarts one node: compose plus the verb.
TEST_NATS_CONTROL ?= docker compose --project-directory $(CURDIR)
export TEST_NATS_URL TEST_NATS_CONTROL
# The Bun suite of the command that publishes the models, which afd_db's
# catalogue test runs, with the apps' beside it, against a freshly migrated
# database.
TEST_CATALOGUE_SUITE ?= $(CURDIR)/playbooks/operations/models
export TEST_CATALOGUE_SUITE

# The invite email's sink: its SMTP port and the API it is read back from.
TEST_MAILPIT_SMTP_PORT ?= $(AGENTSFLEET_MAILPIT_SMTP_PORT)
TEST_MAILPIT_URL ?= http://127.0.0.1:$(AGENTSFLEET_MAILPIT_UI_PORT)
export TEST_MAILPIT_SMTP_PORT TEST_MAILPIT_URL

# The second OpenID provider, and the secret of its one client and one API key:
# the seed, filled out to the 64 characters Rauthy asks for.
TEST_RAUTHY_URL ?= http://127.0.0.1:$(AGENTSFLEET_RAUTHY_PORT)/auth/v1
TEST_RAUTHY_SECRET ?= $(AGENTSFLEET_RAUTHY_SEED)000000000000000000000000
export TEST_RAUTHY_URL TEST_RAUTHY_SECRET

# Idempotent: `up --wait` is a no-op when everything is healthy.
_ensure-test-infra:
	@if ! docker info >/dev/null 2>&1; then \
	  echo "✗ Docker daemon is not running — start Docker Desktop / dockerd and retry."; \
	  exit 1; \
	fi
	@# No stale-container sweep: compose namespaces per project, and a sweep by
	@# fixed name once destroyed a sibling worktree's run mid-flight.
	@echo "→ [infra] Host ports: postgres=$(AGENTSFLEET_PG_HOST_PORT) api=$(AGENTSFLEET_API_HOST_PORT) mailpit=$(AGENTSFLEET_MAILPIT_SMTP_PORT)/$(AGENTSFLEET_MAILPIT_UI_PORT) nats=$(AGENTSFLEET_NATS_BASE_PORT)-$(AGENTSFLEET_NATS_PORT_3) rauthy=$(AGENTSFLEET_RAUTHY_PORT)"
	@echo "→ [infra] Starting postgres + mailpit + nats + rauthy (waiting for healthchecks)..."
	@docker compose up -d --wait --remove-orphans postgres mailpit ant bee elk rauthy
	@echo "✓ [infra] postgres + mailpit + nats + rauthy ready"

# Drops every app schema, since suites leave fixture rows behind. The bus keeps
# nothing (core NATS), so there is nothing else to reset.
_reset-test-db: _ensure-test-infra
	@echo "→ [infra] Resetting test database schemas to a clean state..."
	@docker compose cp playbooks/operations/teardown/database/teardown.sql postgres:/tmp/teardown.sql >/dev/null
	@out=$$(docker compose exec -T postgres psql -U agentsfleet -d agentsfleetdb -v ON_ERROR_STOP=1 -q -f /tmp/teardown.sql 2>&1) || { echo "✗ [infra] teardown.sql failed"; echo "$$out"; exit 1; }; echo "$$out" | grep -v "^NOTICE:" | grep -v "^psql:" || true
	@docker compose exec -T postgres rm -f /tmp/teardown.sql >/dev/null
	@echo "✓ [infra] Schemas dropped; migrations will rebuild on next step"

# Every suite reads the apps from the database, so a lane publishes them once its
# schema is in place, with the command an operator's gate runs. The table is
# emptied first: a suite's own app stays behind under KEEP_TEST_STATE=1, and the
# command refuses a published app that its list lacks.
define _publish_apps
docker compose exec -T postgres psql -U agentsfleet -d agentsfleetdb -v ON_ERROR_STOP=1 -q -c 'TRUNCATE app.catalog' && \
DATABASE_URL="$(TEST_DATABASE_URL)" bun playbooks/operations/apps/seed.ts --apply \
  || { echo "✗ [infra] publishing the apps failed"; exit 1; }
endef

# KEEP_TEST_STATE=1 skips the reset for the inner loop. CI never sets it: a
# green run under it proves nothing about a clean checkout.
TEST_STATE_DEP := $(if $(KEEP_TEST_STATE),_ensure-test-infra,_reset-test-db)
