.PHONY: acceptance acceptance-build acceptance-e2e acceptance-execution acceptance-cli

ACCEPTANCE_SCOPE ?= full

# The whole stack from this checkout on a Linux machine (privileged Docker);
# people start it through `orly burst`, not on a laptop.
acceptance:  ## Build and start the full stack on this Linux machine, then run acceptance (SUITE=e2e|cli|execution; default: all).
	@bash deploy/local/acceptance.sh "$(SUITE)"

_ACCEPTANCE_TARGET = $(abspath $(or $(CARGO_TARGET_DIR),$(RUSTD_DIR)/target))

# Two builds, so one binary's features cannot reach the other. Mode 755, because
# acceptance.sh builds under umask 077 and any user may start a staged binary.
acceptance-build:  ## Build the daemon, runner, CLI and dashboard for acceptance.
	@echo "→ [acceptance] Building the daemon, runner, CLI and dashboard..."
	@mkdir -p dist/acceptance
	@cd $(RUSTD_DIR) && cargo build --locked --bin agentsfleetd --target-dir "$(_ACCEPTANCE_TARGET)"
	@cd $(RUSTD_DIR) && cargo build --locked --bin agentsfleet-runner --target-dir "$(_ACCEPTANCE_TARGET)"
	@install -m 755 "$(_ACCEPTANCE_TARGET)/debug/agentsfleetd" "$(_ACCEPTANCE_TARGET)/debug/agentsfleet-runner" dist/acceptance
	@cd cli && rm -rf dist && bun run --bun build
	@cd ui/packages/app && rm -rf .next && bun run --bun build

# Local twins of CI's acceptance jobs: same command, target from the environment.
# `acceptance-execution` is one journey of acceptance-e2e, for the inner loop.

acceptance-e2e:  ## Dashboard acceptance (ACCEPTANCE_SCOPE=full|post-deploy|soak-mini|ten-fleets; default: full).
	@echo "→ [app] Running dashboard acceptance e2e (Clerk sign-in + lifecycle)..."
	@case "$(ACCEPTANCE_SCOPE)" in \
	  full) set -- ;; \
	  post-deploy) set -- --project=journeys --grep=@post-deploy ;; \
	  soak-mini) set -- --project=soak --grep=@soak-mini ;; \
	  ten-fleets) set -- --project=soak --grep=@soak-marathon ;; \
	  *) printf 'Unknown ACCEPTANCE_SCOPE: %s\n' "$(ACCEPTANCE_SCOPE)" >&2; exit 2 ;; \
	esac; \
	cd ui/packages/app && AGENTSFLEET_ACCEPTANCE_SCOPE="$(ACCEPTANCE_SCOPE)" bun run test:e2e:acceptance "$$@"
	@echo "✓ [app] dashboard acceptance e2e passed"

acceptance-execution:  ## The research-chat journey alone (chat, web, image, browser, memory vs live API). A slice of acceptance-e2e, never its replacement.
	@echo "→ [app] Running the research-chat journey..."
	@cd ui/packages/app && bun run test:e2e:acceptance:execution
	@echo "✓ [app] research-chat journey passed"

acceptance-cli:  ## CLI live acceptance — agentsfleet login + token lifecycle + journeys vs live API (deterministic specs run in test-unit-cli)
	@echo "→ [agentsfleet] Running CLI live acceptance e2e (login + token lifecycle)..."
	@cd cli && bun run test:acceptance:live:run
	@echo "✓ [agentsfleet] CLI acceptance e2e passed"
