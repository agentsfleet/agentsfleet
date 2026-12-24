# The URL is derived without starting infrastructure or reading credentials. It
# is deferred (`=`) because only `bench-http` reads it, and the other targets
# should not pay a shell for it.
LOCAL_DAEMON_URL = $(shell bash scripts/local-dev.sh url)

.PHONY: up down status _ensure-local-daemon seed-models seed-apps

up:  ## Reuse shared infrastructure and start this worktree's native daemon
	@bash scripts/local-dev.sh up
	@if [ "$${FOLLOW_LOGS:-1}" = "1" ]; then bash scripts/local-dev.sh logs; fi

down:  ## Stop this daemon, or remove an orphan stack with DEV_STACK=<compose project>
	@if [ -n "$(DEV_STACK)" ]; then bash scripts/local-dev.sh infra-down "$(DEV_STACK)"; else bash scripts/local-dev.sh down; fi

status:  ## List shared development stacks, registered worktrees and container states
	@bash scripts/local-dev.sh status

_ensure-local-daemon:
	@if [ -n "$${LOCAL_DEV_BINARY:-}" ]; then bash scripts/local-dev.sh ensure; else FOLLOW_LOGS=0 $(MAKE) --no-print-directory up; fi

# Always this worktree's own database, whatever DATABASE_URL the shell holds. dev
# and prod take their lists only through the 00_gate.sh beside each seed.ts.
seed-models:  ## Compare this worktree's database with the model prices (APPLY=1 to write)
seed-apps:  ## Compare this worktree's database with the list of apps (APPLY=1 to write)
seed-models seed-apps:
	@bash -c 'source scripts/local-dev.sh && \
	  DATABASE_URL="postgres://agentsfleet:agentsfleet@127.0.0.1:$$AGENTSFLEET_PG_HOST_PORT/$$DEV_DB?sslmode=disable" \
	  bun playbooks/operations/$(@:seed-%=%)/seed.ts $(if $(filter 1,$(APPLY)),--apply)'
