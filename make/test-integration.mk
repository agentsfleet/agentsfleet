# The Rust lane against live Postgres + NATS (make/test-infra.mk).
.PHONY: test-integration test-coverage-merge rustd-coverage-shards _migrate-test-db _integration-plain _integration-coverage

# The schema, once per lane, through the daemon's own `migrate`, so it applies
# the way a deployment does. The reset is its prerequisite, not a sibling, so
# `make -j` cannot run the two at once.
# The API login is idempotent (roles outlive the reset); its bounds equal
# afd_db::login's constants, which `the_api_login_runs_under_the_intake_bounds` reads back.
define _api_login
docker compose exec -T postgres psql -U agentsfleet -d agentsfleetdb -v ON_ERROR_STOP=1 -q -c \
  "DO \$$\$$ BEGIN CREATE ROLE $(TEST_DATABASE_API_LOGIN) LOGIN PASSWORD '$(TEST_DATABASE_API_LOGIN)' IN ROLE api_runtime; EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL; END \$$\$$" \
  >/dev/null || { echo "✗ [infra] API login failed"; exit 1; }; \
docker compose exec -T postgres psql -U agentsfleet -d agentsfleetdb -v ON_ERROR_STOP=1 -q \
  -c "ALTER ROLE $(TEST_DATABASE_API_LOGIN) SET lock_timeout = '2000ms'" \
  -c "ALTER ROLE $(TEST_DATABASE_API_LOGIN) SET statement_timeout = '5000ms'" \
  >/dev/null || { echo "✗ [infra] API login bounds failed"; exit 1; }; \
echo "✓ [infra] API login $(TEST_DATABASE_API_LOGIN) holds api_runtime, under afd_db::login's bounds"
endef

_migrate-test-db: $(TEST_STATE_DEP)
	@echo "→ [infra] Applying migrations once, for the whole lane..."; \
	cd $(RUSTD_DIR) && DATABASE_URL_MIGRATOR="$(TEST_DATABASE_URL)" \
	  $(if $(KERNEL_PREBUILT_DIR),$$( [ -x ./target/debug/agentsfleetd ] && echo ./target/debug/agentsfleetd || echo "$(abspath $(KERNEL_PREBUILT_DIR))/agentsfleetd" ) migrate,cargo run --locked --all-features --quiet --bin agentsfleetd -- migrate) \
	  || { echo "✗ [infra] migrate failed"; exit 1; }
	@echo "✓ [infra] Schema applied"
	@$(_api_login)
	@$(_publish_apps)

# A test's name decides its lane: a binary or a module named `test_integration_*`
# runs here, with nothing `#[ignore]`d, and every other test runs in
# test-unit-rust, which still compiles and lints these. The profiles that split
# the work are rustd/.config/nextest.toml's. `integration` skips the tests that
# need the cluster to themselves (`test_integration_bus_exclusive` stops a NATS
# node), which the `exclusive` profile runs apart, and the ones that need a
# Kernel-based Virtual Machine (KVM) host (test-integration-kvm).

# One lane proves integration everywhere. Bare, it runs every integration test.
# RUSTD_COVERAGE=1 runs both test tiers under the coverage instrument instead,
# every shard in turn or one with RUSTD_SHARD=<shard>, which is how Continuous
# Integration (CI) splits the lane across machines.
test-integration: $(if $(RUSTD_COVERAGE),_integration-coverage,_integration-plain)  ## Run the Rust integration suite against compose Postgres + NATS (RUSTD_COVERAGE=1 measures coverage, RUSTD_SHARD=<one> measures one Continuous Integration shard)
	@:

_integration-plain: $(TEST_STATE_DEP) _migrate-test-db
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@$(if $(filter command line environment,$(origin RUSTD_SHARD)),echo "✗ [rustd] RUSTD_SHARD names a coverage shard; add RUSTD_COVERAGE=1"; exit 1,true)
	@echo "→ [rustd] Running the Rust integration suite against $(TEST_DATABASE_URL)..."; \
	$(call _rust_lane,rustd-integration.log,[rustd] integration suite,cargo nextest run --profile integration --locked --workspace --all-features)
	@echo "→ [rustd] Running the tests that need the cluster to themselves..."; \
	$(call _rust_lane,rustd-integration-exclusive.log,[rustd] integration suite (exclusive),cargo nextest run --profile exclusive --locked --workspace --all-features)

# The merged Rust floor: the merged line coverage holds it, and the patch
# holds RUSTD_PATCH_FLOOR below. Change it here and every grade moves; Codecov
# reports Rust without a status, so it carries no copy (codecov.yml).
# A ratchet toward 100%: raise it when a run beats it, lower it only on Indy's
# word, recorded here. The judge compares exact decimals, so a fraction is
# enforced, not rounded. 99 since Dec 19, 2026: "Can we move our coverage to
# 99% in rust and patch coverage" -> "if so i command you to do that". No
# per-file floor, as on main since Nov 06, 2026 ("Use aggregate gates only");
# M253_004 switched one on and Indy removed it on Nov 23, 2026: "Can you move
# or remove the individual file coverage".
RUSTD_COVERAGE_FLOOR ?= 99
# The patch, the Rust lines a branch adds, holds a floor of its own above the
# merged one (Indy, Dec 16, 2026: "Ensure the Rust patch coverage is > 99% can
# we move the notch for Rust % coverage above 99%" -> confirmed "Yes").
RUSTD_PATCH_FLOOR ?= 99

# Out of the denominator, on Indy's call: whole-file test_util modules (fixture
# code; a filename filter cannot see in-file `#[cfg]` helpers, which still count).
RUSTD_COVERAGE_IGNORE ?= (/src/test_util(/mod)?\.rs$$)

# A shard reports only the tests it ran, so scripts/rustd_coverage.py merges the
# shards' lcov files and grades the union once; a local unsharded run uses the
# same judge. An empty base skips the patch grade.
RUSTD_PATCH_BASE ?= $(shell git merge-base HEAD origin/main 2>/dev/null)
# guffbolt and guffbolt-ai, the published harness and its providers, hold a
# floor of their own beside the global one, over their own lines of the union.
RUSTD_GUFFBOLT_FLOOR ?= 99
_RUSTD_COVERAGE_JUDGE = python3 scripts/rustd_coverage.py --floor $(RUSTD_COVERAGE_FLOOR) \
  --crate-floor guffbolt=$(RUSTD_GUFFBOLT_FLOOR) --crate-floor guffbolt-ai=$(RUSTD_GUFFBOLT_FLOOR) \
  $(if $(RUSTD_PATCH_BASE),--patch-floor $(RUSTD_PATCH_FLOOR) --patch-base $(RUSTD_PATCH_BASE))

# Each shard owns its Postgres and NATS; test-coverage-merge grades them.
# A shard is a layer group, named by folder globs under rustd/ as the unit
# shards are (make/test-unit.mk), so a crate is measured in the shard of the
# folder it sits in:
#   foundation  the foundation/ and protocol/ layers
#   harness     the harness/ layer
#   runner      the runner/ and guest/ layers
#   daemon-api   the daemon/ layer's API crates: afd_api*
#   daemon-fleet the daemon/ layer's fleet crates: afd_fleet*
#   daemon-main  the daemon/ layer's binary crate: crates/daemon/main (`agentsfleetd`)
#   daemon       the rest of the daemon/ layer (its _EXCEPT line names what it
#                hands to daemon-api, daemon-fleet, and daemon-main), then the
#                suites that need the cluster alone (afd_bus holds them)
#   e2e         the daemon-and-runner suites (af_e2e) that start no runner;
#               the ones that do run on a Kernel-based Virtual Machine (KVM)
#               host (test-integration-kvm)
#   guffbolt    the published harness and its providers, guffbolt-ai, each
#               graded at RUSTD_GUFFBOLT_FLOOR too
# af_e2e's tests/layers.rs proves every member lands in exactly one layer group,
# and that RUSTD_SHARDS names each group once or as its
# parts; a filter matching nothing fails the lane.
# RUSTD_SHARD names one shard, which writes lcov-<shard>.info and grades
# nothing; unset runs every shard and grades. Any other subset is refused.
RUSTD_COVER_FOUNDATION_DIRS := crates/foundation/* crates/protocol/*
RUSTD_COVER_HARNESS_DIRS := crates/harness/*
RUSTD_COVER_RUNNER_DIRS := crates/runner/* crates/guest/*
RUSTD_COVER_DAEMON_API_DIRS := crates/daemon/afd_api*
RUSTD_COVER_DAEMON_FLEET_DIRS := crates/daemon/afd_fleet*
RUSTD_COVER_DAEMON_MAIN_DIRS := crates/daemon/main
RUSTD_COVER_DAEMON_DIRS := crates/daemon/*
RUSTD_COVER_DAEMON_EXCEPT := $(RUSTD_COVER_DAEMON_API_DIRS) $(RUSTD_COVER_DAEMON_FLEET_DIRS) $(RUSTD_COVER_DAEMON_MAIN_DIRS)
RUSTD_COVER_E2E_DIRS := crates/e2e/*
RUSTD_COVER_GUFFBOLT_DIRS := guffbolt guffbolt-ai
RUSTD_SHARDS := foundation harness runner daemon-api daemon-fleet daemon-main daemon e2e guffbolt
# Shards whose tests open Postgres or NATS. Pure-Rust shards (`foundation`,
# `harness`, `runner`, `guffbolt`) never touch either datastore; skipping
# compose startup and `agentsfleetd -- migrate` on those saves ~5 minutes of
# compile time per shard and keeps their coverage cache half the size.
RUSTD_DB_SHARDS := daemon-api daemon-fleet daemon-main daemon e2e
RUSTD_SHARD ?= $(RUSTD_SHARDS)
# Plus the kernel lane's five purpose-named KVM reports: not shards, because
# they need root and a real Linux kernel with `/dev/kvm`.
RUSTD_COVERAGE_REPORTS := $(RUSTD_SHARDS) kernel-sandbox kernel-toolbox kvm-runner-stream kvm-runner-workflows kvm-recovery-drills

# The coverage shards run under libtest, one process per test binary, as they
# always did: nextest's process per test would write one profile per test (about
# 1.5 MB each, some 2,400 in the daemon shard) and run binaries side by side
# against one database. The cluster and kernel cases run apart. The fleet
# counter assertion also needs its own process to measure an exact delta.
_COVER_EXCLUSIVE := test_integration_bus_exclusive
_COVER_KVM := test_integration_rust_runner test_integration_runner_schedule_tool test_integration_runner_stream::recovery recovery_process::
_COVER_FLEET_COUNTER := test_integration_durable_tasks::decisions::goal_stops::a_goal_blocked_report_settles_blocked
_COVER_SKIP_EXCLUSIVE := $(addprefix --skip ,$(_COVER_EXCLUSIVE))
_COVER_SKIP_KVM := $(addprefix --skip ,$(_COVER_KVM))
_RUSTD_COVER := cargo llvm-cov --locked --no-report --all-features --no-fail-fast
# The packages of shard $(1): its folders' crates, less the skipped ones and the
# crates of the folders it hands to another shard (RUSTD_COVER_<NAME>_EXCEPT).
_rustd_shard = $(filter-out $(call _rustd_dirs,$(RUSTD_COVER_$(1)_EXCEPT)),$(call _rustd_dirs,$(RUSTD_COVER_$(1)_DIRS)))
# $(call _rustd_shard_lane,<NAME>,<shard>,<label>[,<skips>]): one shard's
# crates, every test run once but the ones named in <skips>.
_rustd_shard_lane = $(call _rust_lane,rustd-coverage-$(2).log,[rustd] coverage: $(3),$(_RUSTD_COVER) $(call _rustd_packages,$(call _rustd_shard,$(1))) $(if $(4),-- $(4)))
_RUSTD_SHARD_UNKNOWN := $(filter-out $(RUSTD_SHARDS),$(RUSTD_SHARD))
_RUSTD_SHARD_ALL := $(if $(filter-out $(RUSTD_SHARD),$(RUSTD_SHARDS)),,yes)
_RUSTD_SHARD_ONE := $(if $(filter 1,$(words $(RUSTD_SHARD))),yes,)
_RUSTD_SHARD_NEEDS_DB := $(if $(filter $(RUSTD_DB_SHARDS),$(RUSTD_SHARD)),yes,)
_RUSTD_SHARD_LCOV := $(RUSTD_DIR)/lcov-$(RUSTD_SHARD).info

# The instrument sits where the datastores are; every test still runs once.
# Migrating through `cargo llvm-cov run --no-report` measures the migrator too
# on datastore shards. `--no-report` is accumulate mode, so the explicit `clean`
# runs once, first; cargo-llvm-cov refuses `--no-clean` beside it.
_integration-coverage: $(if $(_RUSTD_SHARD_NEEDS_DB),$(TEST_STATE_DEP))
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(if $(_RUSTD_SHARD_UNKNOWN),echo "✗ [rustd] unknown RUSTD_SHARD: $(_RUSTD_SHARD_UNKNOWN) (known: $(RUSTD_SHARDS))"; exit 1,true)
	@$(if $(or $(_RUSTD_SHARD_ALL),$(_RUSTD_SHARD_ONE)),true,echo "✗ [rustd] RUSTD_SHARD is one shard or unset; '$(RUSTD_SHARD)' would grade part of the lane"; exit 1)
	@echo "→ [rustd] Removing stale instrumented workspace artifacts..."; \
	cd $(RUSTD_DIR) && cargo llvm-cov clean --locked --workspace
ifeq ($(_RUSTD_SHARD_NEEDS_DB),yes)
	@echo "→ [infra] Applying migrations through the instrumented daemon..."; \
	started=$$(date +%s); \
	cd $(RUSTD_DIR) && DATABASE_URL_MIGRATOR="$(TEST_DATABASE_URL)" \
	  cargo llvm-cov run --locked --all-features --no-report --bin agentsfleetd -- migrate \
	  || { echo "✗ [infra] instrumented migrate failed"; exit 1; }; \
	echo "✓ [infra] Instrumented schema applied ($$(( $$(date +%s) - started ))s, its build included)"
	@$(_api_login)
	@$(_publish_apps)
endif
ifneq ($(filter foundation,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard foundation: the foundation and protocol layers..."; \
	$(call _rustd_shard_lane,FOUNDATION,foundation,foundation and protocol)
endif
ifneq ($(filter harness,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard harness: the harness layer..."; \
	$(call _rustd_shard_lane,HARNESS,harness,harness)
endif
ifneq ($(filter runner,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard runner: the runner and guest layers..."; \
	$(call _rustd_shard_lane,RUNNER,runner,runner)
endif
ifneq ($(filter daemon-api,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon-api: the daemon layer's API suites..."; \
	$(call _rustd_shard_lane,DAEMON_API,daemon-api,daemon API)
endif
ifneq ($(filter daemon-fleet,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon-fleet: the daemon layer's fleet suites..."; \
	$(call _rustd_shard_lane,DAEMON_FLEET,daemon-fleet,daemon fleet,--skip $(_COVER_FLEET_COUNTER))
	@$(call _rust_lane,rustd-coverage-daemon-fleet-counter.log,[rustd] coverage: fleet counter,$(_RUSTD_COVER) $(call _rustd_packages,$(call _rustd_shard,DAEMON_FLEET)) -- --exact $(_COVER_FLEET_COUNTER))
endif
ifneq ($(filter daemon-main,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon-main: the agentsfleetd binary suites..."; \
	$(call _rustd_shard_lane,DAEMON_MAIN,daemon-main,daemon binary)
endif
ifneq ($(filter daemon,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon: the daemon layer, then the suites that need the cluster alone..."; \
	$(call _rustd_shard_lane,DAEMON,daemon,daemon,$(_COVER_SKIP_EXCLUSIVE)); \
	$(call _rust_lane,rustd-coverage-daemon-exclusive.log,[rustd] coverage: daemon (exclusive),$(_RUSTD_COVER) $(call _rustd_packages,$(call _rustd_shard,DAEMON)) -- --test-threads=1 $(_COVER_EXCLUSIVE))
endif
ifneq ($(filter e2e,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard e2e: the daemon-and-runner suites that start no runner..."; \
	$(call _rustd_shard_lane,E2E,e2e,daemon and runner (no runner started),$(_COVER_SKIP_KVM))
endif
ifneq ($(filter guffbolt,$(RUSTD_SHARD)),)
	@# The suite that runs examples/minimax_chat needs it built and measured
	@# here, as the e2e shard builds its fixture. A dummy key and a port that
	@# refuses the connection end it on its failure branch, with no network call.
	@cd $(RUSTD_DIR) && MINIMAX_API_KEY=coverage cargo llvm-cov run --locked --all-features --no-report \
	  -p guffbolt --example minimax_chat -- http://127.0.0.1:9
	@echo "→ [rustd] Shard guffbolt: the published harness and its providers..."; \
	$(call _rustd_shard_lane,GUFFBOLT,guffbolt,guffbolt and guffbolt-ai)
endif
ifeq ($(_RUSTD_SHARD_ALL),yes)
	@echo "→ [rustd] Rendering the run's profile, then grading the floor..."; \
	$(call _lcov_report,lcov-all.info)
	@$(_RUSTD_COVERAGE_JUDGE) --out $(RUSTD_DIR)/lcov.info $(RUSTD_DIR)/lcov-all.info
else
	@echo "→ [rustd] Rendering shard $(RUSTD_SHARD)'s profile; test-coverage-merge grades the floor..."; \
	started=$$(date +%s); \
	$(call _lcov_report,lcov-$(RUSTD_SHARD).info,lcov-$(RUSTD_SHARD).rev); \
	echo "✓ [rustd] shard $(RUSTD_SHARD)'s profile rendered ($$(( $$(date +%s) - started ))s)"
	@echo "✓ [rustd] shard $(RUSTD_SHARD) measured: $(_RUSTD_SHARD_LCOV)"
endif

# The floor over every shard's report, for CI's merge job; a missing shard, or
# one measured at another commit, is refused.
test-coverage-merge:  ## Grade the Rust line floor once over every shard's lcov report
	@$(_RUSTD_COVERAGE_JUDGE) --revision "$$(git rev-parse HEAD)" --out $(RUSTD_DIR)/lcov.info \
	  $(foreach report,$(RUSTD_COVERAGE_REPORTS),$(RUSTD_DIR)/lcov-$(report).info)

# The shard names, for the workflow's matrix: the list lives here once.
rustd-coverage-shards:  ## Print the Rust coverage lane's shard names
	@echo '$(RUSTD_SHARDS)'
