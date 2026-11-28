# The Rust lanes against live Postgres + NATS (make/test-infra.mk). Recipes `cd`
# into rustd/ rather than pass `--manifest-path`: rustup picks the toolchain from
# the working directory, and the pinned one is in rustd/rust-toolchain.toml.
.PHONY: test-integration-rustd test-integration-kvm test-coverage-rustd test-coverage-rustd-merge rustd-coverage-shards _migrate-test-db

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
	  cargo run --locked --quiet --bin agentsfleetd -- migrate \
	  || { echo "✗ [infra] migrate failed"; exit 1; }
	@echo "✓ [infra] Schema applied"
	@$(_api_login)

# Integration tests are `#[ignore]`d and run only here, with `--ignored`;
# test-unit-rustd still compiles and lints them. afd_bench is excluded: its
# sampled counters are measurements, not assertions.
#
# $(call _rust_lane,<tally>,<label>,<command>) closes two false passes:
# `bash -o pipefail` keeps cargo's status through `tee` (/bin/sh is dash in CI),
# and zero passed tests fails, since a selection matching nothing exits 0.
define _rust_lane
mkdir -p "$(CURDIR)/.tmp"; \
tally="$(CURDIR)/.tmp/$(1)"; \
rm -f "$$tally"; \
bash -o pipefail -c 'cd "$(RUSTD_DIR)" && { $(WITH_PROGRESS) "$(2)" -- $(3) ; } 2>&1 | tee "$$0"' "$$tally"; \
status=$$?; \
ran=$$(sed -n 's/.* \([0-9][0-9]*\) passed.*/\1/p' "$$tally" 2>/dev/null | awk '{ t += $$1 } END { print t + 0 }'); \
if [ "$$status" -ne 0 ]; then \
  echo "✗ $(2) failed (exit $$status)"; \
  exit "$$status"; \
elif [ "$$ran" -eq 0 ]; then \
  echo "✗ $(2) ran no tests — a selection matching nothing is not a pass"; \
  exit 1; \
else \
  echo "✓ $(2) — $$ran passed"; \
fi
endef

# Modules that need the cluster to themselves (`integration_bus_exclusive` stops
# a NATS node), run apart; both invocations share this one filter.
EXCLUSIVE_FILTER := integration_bus_exclusive
EXCLUSIVE_SKIP := $(addprefix --skip ,$(EXCLUSIVE_FILTER))

test-integration-rustd: $(TEST_STATE_DEP) _migrate-test-db  ## Run the Rust substrate integration suite against compose Postgres + NATS
	@command -v cargo >/dev/null 2>&1 || { echo "✗ cargo not found. Install via: mise install rust"; exit 1; }
	@echo "→ [rustd] Running the Rust integration suite against $(TEST_DATABASE_URL)..."; \
	$(call _rust_lane,rustd-integration.log,[rustd] integration suite,cargo test --locked --workspace --exclude afd_bench --all-features --test "*" --no-fail-fast -- --ignored $(EXCLUSIVE_SKIP) $(KVM_E2E_SKIP))
	@echo "→ [rustd] Running the tests that need the cluster to themselves..."; \
	$(call _rust_lane,rustd-integration-exclusive.log,[rustd] integration suite (exclusive),cargo test --locked --workspace --exclude afd_bench --all-features --test "*" --no-fail-fast -- --ignored --test-threads=1 $(EXCLUSIVE_FILTER))

# The daemon-and-runner suites that start a runner. A runner builds each sandbox
# as a Firecracker microVM, so these run only where one boots: Linux, root, a
# usable /dev/kvm, and the toolbox image and guest kernel and initramfs the
# kernel lane takes (AFR_TOOLBOX_IMAGE, AFR_GUEST_KERNEL, AFR_GUEST_INITRD,
# AFR_TOOLBOX_SOURCE). CI's kernel job runs them beside that lane
# (test-coverage-runner-kernel); every other lane skips them by name. The drills
# checkpoint into the CI R2 bucket, so they read AGENTSFLEET_R2_CI_* too. A
# test that starts a runner joins the filter by its module path.
KVM_E2E_FILTER := integration_rust_runner integration_runner_schedule_tool integration_runner_stream::recovery recovery_process::
KVM_E2E_SKIP := $(addprefix --skip ,$(KVM_E2E_FILTER))

test-integration-kvm: $(TEST_STATE_DEP) _migrate-test-db  ## Run the daemon-and-runner suites that start a runner, on a KVM host (Linux, root, the toolbox and guest artifacts)
	@command -v cargo >/dev/null 2>&1 || { echo "✗ cargo not found. Install via: mise install rust"; exit 1; }
	@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture
	@echo "→ [rustd] Running the suites that start a runner on this KVM host..."; \
	$(call _rust_lane,rustd-integration-kvm.log,[rustd] KVM suites,CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo test --locked -p af_e2e --all-features --test e2e_suite --no-fail-fast -- --ignored $(KVM_E2E_FILTER))

# The merged Rust floor: the merged line coverage holds it, and the patch
# holds RUSTD_PATCH_FLOOR below. Change it here and every grade moves; Codecov
# reports Rust without a status, so it carries no copy (codecov.yml).
# A ratchet toward 100%: raise it when a run beats it, lower it only on Indy's
# word, recorded here. The judge compares exact decimals, so a fraction is
# enforced, not rounded. 98 since Nov 22, 2026: "if you can't meet 99 make it
# 98 we can always improve". No per-file floor, as on main since Nov 06, 2026
# ("Use aggregate gates only"); M253_004 switched one on and Indy removed it on
# Nov 23, 2026: "Can you move or remove the individual file coverage".
RUSTD_COVERAGE_FLOOR ?= 98
# The patch, the Rust lines a branch adds, holds a floor of its own above the
# merged one (Indy, Nov 27, 2026: "the coverage of the changes of rust in this
# Pr must bne 99%").
RUSTD_PATCH_FLOOR ?= 99

# Out of the denominator, on Indy's calls: whole-file test_util modules (fixture
# code; a filename filter cannot see in-file `#[cfg]` helpers, which still count)
# and afd_bench, a measuring instrument nothing ships. codecov.yml ignores the
# same paths. afd_bench's tests still run.
RUSTD_COVERAGE_IGNORE ?= (/src/test_util(/mod)?\.rs$$|/crates/daemon/afd_bench/)

# A shard reports only the tests it ran, so scripts/rustd_coverage.py merges the
# shards' lcov files and grades the union once; a local unsharded run uses the
# same judge. An empty base skips the patch grade.
RUSTD_PATCH_BASE ?= $(shell git merge-base HEAD origin/main 2>/dev/null)
# guffbolt and guffbolt-ai, the published harness and its providers, hold a
# floor of their own beside the global one, over their own lines of the union.
RUSTD_GUFFBOLT_FLOOR ?= 99
_RUSTD_COVERAGE_JUDGE = PYTHONDONTWRITEBYTECODE=1 python3 scripts/rustd_coverage.py --floor $(RUSTD_COVERAGE_FLOOR) \
  --crate-floor guffbolt=$(RUSTD_GUFFBOLT_FLOOR) --crate-floor guffbolt-ai=$(RUSTD_GUFFBOLT_FLOOR) \
  $(if $(RUSTD_PATCH_BASE),--patch-floor $(RUSTD_PATCH_FLOOR) --patch-base $(RUSTD_PATCH_BASE))

# Each shard owns its Postgres and NATS; test-coverage-rustd-merge grades them.
# A shard is a layer group, named by folder globs under rustd/ as the unit
# shards are (make/test-unit.mk), so a crate is measured in the shard of the
# folder it sits in:
#   foundation  the foundation/ and protocol/ layers
#   harness     the harness/ layer
#   runner      the runner/ and guest/ layers
#   daemon-api  the daemon/ layer's two heaviest suites: afd_api* and afd_fleet*
#   daemon      the rest of the daemon/ layer, then the suites that need the
#               cluster alone (afd_bus holds them)
#   e2e         the daemon-and-runner suites (af_e2e) that start no runner;
#               the ones that do run on a KVM host (test-integration-kvm)
#   guffbolt    the published harness and its providers, guffbolt-ai, each
#               graded at RUSTD_GUFFBOLT_FLOOR too
# afd_bench is measured by no shard: its sampled counters are measurements,
# not assertions, and RUSTD_COVERAGE_IGNORE keeps its lines out of the floor.
# af_e2e's tests/layers.rs proves every member lands in exactly one layer group
# or in RUSTD_COVER_SKIP, and that RUSTD_SHARDS names each group once or as its
# parts; a filter matching nothing fails the lane.
# RUSTD_SHARD names one shard, which writes lcov-<shard>.info and grades
# nothing; unset runs every shard and grades. Any other subset is refused.
RUSTD_COVER_FOUNDATION_DIRS := crates/foundation/* crates/protocol/*
RUSTD_COVER_HARNESS_DIRS := crates/harness/*
RUSTD_COVER_RUNNER_DIRS := crates/runner/* crates/guest/*
RUSTD_COVER_DAEMON_API_DIRS := crates/daemon/afd_api* crates/daemon/afd_fleet*
RUSTD_COVER_DAEMON_DIRS := crates/daemon/afd_ad* crates/daemon/afd_app* crates/daemon/afd_au* crates/daemon/afd_b* crates/daemon/afd_c* crates/daemon/afd_d* crates/daemon/afd_g* crates/daemon/afd_h* crates/daemon/afd_i* crates/daemon/afd_m* crates/daemon/afd_o* crates/daemon/afd_r* crates/daemon/afd_s* crates/daemon/afd_t* crates/daemon/afd_v* crates/daemon/main
RUSTD_COVER_E2E_DIRS := crates/e2e/*
RUSTD_COVER_GUFFBOLT_DIRS := guffbolt guffbolt-ai
RUSTD_COVER_SKIP := afd_bench
RUSTD_SHARDS := foundation harness runner daemon-api daemon e2e guffbolt
RUSTD_SHARD ?= $(RUSTD_SHARDS)
# Plus the kernel lane's report (test-coverage-runner-kernel), which runs the
# suites that start a runner too: not a shard, because it needs root and a real
# kernel.
RUSTD_COVERAGE_REPORTS := $(RUSTD_SHARDS) kernel

_RUSTD_COVER := cargo llvm-cov --locked --no-report --all-features --no-fail-fast
_rustd_packages = $(foreach package,$(1),-p $(package))
# The packages of shard $(1): its folders' crates, less the skipped ones.
_rustd_shard = $(filter-out $(RUSTD_COVER_SKIP),$(call _rustd_dirs,$(RUSTD_COVER_$(1)_DIRS)))
# $(call _rustd_shard_lane,<NAME>,<shard>,<label>): one shard's crates, every
# test run once with the ignored ones included.
_rustd_shard_lane = $(call _rust_lane,rustd-coverage-$(2).log,[rustd] coverage: $(3),$(_RUSTD_COVER) $(call _rustd_packages,$(call _rustd_shard,$(1))) -- --include-ignored $(4))
_RUSTD_SHARD_UNKNOWN := $(filter-out $(RUSTD_SHARDS),$(RUSTD_SHARD))
_RUSTD_SHARD_ALL := $(if $(filter-out $(RUSTD_SHARD),$(RUSTD_SHARDS)),,yes)
_RUSTD_SHARD_ONE := $(if $(filter 1,$(words $(RUSTD_SHARD))),yes,)
_RUSTD_SHARD_LCOV := $(RUSTD_DIR)/lcov-$(RUSTD_SHARD).info

# `--include-ignored` puts the instrument where the datastores are; every test
# still runs once. Migrating through `cargo llvm-cov run --no-report` measures
# the migrator too. `--no-report` is accumulate mode, so the explicit `clean`
# runs once, first; cargo-llvm-cov refuses `--no-clean` beside it.
test-coverage-rustd: $(TEST_STATE_DEP)  ## Run both Rust test tiers under coverage against live datastores (RUSTD_SHARD=<one> for a Continuous Integration shard)
	@command -v cargo-llvm-cov >/dev/null 2>&1 || { echo "✗ cargo-llvm-cov not found. Install via: cargo install cargo-llvm-cov"; exit 1; }
	@$(if $(_RUSTD_SHARD_UNKNOWN),echo "✗ [rustd] unknown RUSTD_SHARD: $(_RUSTD_SHARD_UNKNOWN) (known: $(RUSTD_SHARDS))"; exit 1,true)
	@$(if $(or $(_RUSTD_SHARD_ALL),$(_RUSTD_SHARD_ONE)),true,echo "✗ [rustd] RUSTD_SHARD is one shard or unset; '$(RUSTD_SHARD)' would grade part of the lane"; exit 1)
	@echo "→ [rustd] Removing stale instrumented workspace artifacts..."; \
	cd $(RUSTD_DIR) && cargo llvm-cov clean --locked --workspace
	@echo "→ [infra] Applying migrations through the instrumented daemon..."; \
	started=$$(date +%s); \
	cd $(RUSTD_DIR) && DATABASE_URL_MIGRATOR="$(TEST_DATABASE_URL)" \
	  cargo llvm-cov run --locked --all-features --no-report --bin agentsfleetd -- migrate \
	  || { echo "✗ [infra] instrumented migrate failed"; exit 1; }; \
	echo "✓ [infra] Instrumented schema applied ($$(( $$(date +%s) - started ))s, its build included)"
	@$(_api_login)
ifneq ($(filter foundation,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard foundation: the foundation and protocol layers..."; \
	$(call _rustd_shard_lane,FOUNDATION,foundation,foundation and protocol)
endif
ifneq ($(filter harness,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard harness: the harness layer..."; \
	$(call _rustd_shard_lane,HARNESS,harness,harness)
endif
ifneq ($(filter runner,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard runner: the runner layer..."; \
	$(call _rustd_shard_lane,RUNNER,runner,runner)
endif
ifneq ($(filter daemon-api,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon-api: the daemon layer's API and fleet suites..."; \
	$(call _rustd_shard_lane,DAEMON_API,daemon-api,daemon API and fleet)
endif
ifneq ($(filter daemon,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard daemon: the daemon layer, then the suites that need the cluster alone..."; \
	$(call _rustd_shard_lane,DAEMON,daemon,daemon,$(EXCLUSIVE_SKIP)); \
	$(call _rust_lane,rustd-coverage-daemon-exclusive.log,[rustd] coverage: daemon (exclusive),$(_RUSTD_COVER) $(call _rustd_packages,$(call _rustd_shard,DAEMON)) -- --include-ignored --test-threads=1 $(EXCLUSIVE_FILTER))
endif
ifneq ($(filter e2e,$(RUSTD_SHARD)),)
	@echo "→ [rustd] Shard e2e: the daemon-and-runner suites that start no runner..."; \
	$(call _rustd_shard_lane,E2E,e2e,daemon and runner (no runner started),$(KVM_E2E_SKIP))
endif
ifneq ($(filter guffbolt,$(RUSTD_SHARD)),)
	@# llvm-cov runs `cargo test --tests`, which builds no example, so the suite
	@# that runs examples/minimax_chat needs it built here, as the e2e shard
	@# builds its fixture. A dummy key and a port that refuses the connection
	@# end it on its failure branch, measured, with no network call.
	@cd $(RUSTD_DIR) && MINIMAX_API_KEY=coverage cargo llvm-cov run --locked --all-features --no-report \
	  -p guffbolt --example minimax_chat -- http://127.0.0.1:9
	@echo "→ [rustd] Shard guffbolt: the published harness and its providers..."; \
	$(call _rustd_shard_lane,GUFFBOLT,guffbolt,guffbolt and guffbolt-ai)
endif
ifeq ($(_RUSTD_SHARD_ALL),yes)
	@echo "→ [rustd] Rendering the run's profile, then grading the floor..."; \
	cd $(RUSTD_DIR) && cargo llvm-cov report --locked --workspace \
	  --ignore-filename-regex '$(RUSTD_COVERAGE_IGNORE)' --lcov --output-path lcov-all.info \
	  || { echo "✗ [rustd] lcov report failed"; exit 1; }
	@$(_RUSTD_COVERAGE_JUDGE) --out $(RUSTD_DIR)/lcov.info $(RUSTD_DIR)/lcov-all.info
else
	@echo "→ [rustd] Rendering shard $(RUSTD_SHARD)'s profile; test-coverage-rustd-merge grades the floor..."; \
	started=$$(date +%s); \
	cd $(RUSTD_DIR) && cargo llvm-cov report --locked --workspace \
	  --ignore-filename-regex '$(RUSTD_COVERAGE_IGNORE)' --lcov --output-path lcov-$(RUSTD_SHARD).info \
	  || { echo "✗ [rustd] lcov report failed"; exit 1; }; \
	echo "✓ [rustd] shard $(RUSTD_SHARD)'s profile rendered ($$(( $$(date +%s) - started ))s)"
	@git rev-parse HEAD > $(RUSTD_DIR)/lcov-$(RUSTD_SHARD).rev
	@echo "✓ [rustd] shard $(RUSTD_SHARD) measured: $(_RUSTD_SHARD_LCOV)"
endif

# The floor over every shard's report, for CI's merge job; a missing shard, or
# one measured at another commit, is refused.
test-coverage-rustd-merge:  ## Grade the Rust line floor once over every shard's lcov report
	@$(_RUSTD_COVERAGE_JUDGE) --revision "$$(git rev-parse HEAD)" --out $(RUSTD_DIR)/lcov.info \
	  $(foreach report,$(RUSTD_COVERAGE_REPORTS),$(RUSTD_DIR)/lcov-$(report).info)

# The shard names, for the workflow's matrix: the list lives here once.
rustd-coverage-shards:  ## Print the Rust coverage lane's shard names
	@echo '$(RUSTD_SHARDS)'
