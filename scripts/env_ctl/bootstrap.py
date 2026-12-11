"""Resumable clean-wipe environment bootstrap flow (zero secrets in state file)."""

from __future__ import annotations

import datetime
import json
import os
import pathlib
from typing import Any, Callable

from .manifest import EnvCtlError, environment_block

BOOTSTRAP_STEPS: tuple[str, ...] = (
    "stop_fly_and_disable_runner",
    "teardown_database",
    "deploy_and_migrate",
    "clerk_admin_signup_or_promote",
    "mint_platform_priming_key",
    "seed_model_catalogue",
    "sync_vault_bags",
    "sync_fly_secrets",
    "enroll_runner_and_ready",
)

StepRunner = Callable[[str, dict[str, Any], dict[str, Any]], None]


def expected_confirmation(env_name: str) -> str:
    """Return the exact typed confirmation required before wiping a database."""
    return f"WIPE {env_name.upper()} DATABASE"


def default_state_path(env_name: str) -> pathlib.Path:
    """Return the non-secret checkpoint state path under `~/.local/state/agentsfleet`."""
    xdg = os.environ.get("XDG_STATE_HOME")
    base = pathlib.Path(xdg) if xdg else pathlib.Path.home() / ".local" / "state"
    return base / "agentsfleet" / f"bootstrap-{env_name}.json"


def load_state(state_path: pathlib.Path, env_name: str) -> dict[str, Any]:
    """Load an existing non-secret checkpoint file or initialize a fresh one."""
    if not state_path.is_file():
        return {"schema_version": 1, "env": env_name, "completed_steps": [], "updated_at": ""}
    with state_path.open("r", encoding="utf-8") as handle:
        state = json.load(handle)
    if state.get("env") != env_name:
        raise EnvCtlError(f"state file {state_path} belongs to env={state.get('env')!r}, not {env_name!r}")
    return state


def save_state(state_path: pathlib.Path, state: dict[str, Any]) -> None:
    """Atomically persist non-secret bootstrap progress (0600 permissions)."""
    state_path.parent.mkdir(parents=True, exist_ok=True)
    state["updated_at"] = datetime.datetime.now(datetime.timezone.utc).isoformat()
    tmp = state_path.with_suffix(".tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(state, handle, indent=2, sort_keys=True)
        handle.write("\n")
    tmp.replace(state_path)


def _default_step_runner(step: str, manifest: dict[str, Any], env_cfg: dict[str, Any]) -> None:
    pg_image = manifest.get("pg_image", "pgvector/pgvector:1.0.0-pg19")
    raise EnvCtlError(
        f"interactive execution required for step '{step}' "
        f"(fly_app={env_cfg.get('fly_app')}, pg_image={pg_image}); "
        "pass --plan to preview steps or supply operator callbacks"
    )


def describe_plan(manifest: dict[str, Any], env_name: str) -> list[str]:
    """Return human-readable summary lines for every clean-wipe bootstrap step."""
    env_cfg = environment_block(manifest, env_name)
    pg_image = manifest.get("pg_image", "pgvector/pgvector:1.0.0-pg19")
    app = env_cfg.get("fly_app", "")
    runner_var = env_cfg.get("runner_ready_var", "")
    bag_count = len(manifest.get("vault_bags", {}))
    return [
        f"1. stop_fly_and_disable_runner: stop {app}" + (f" + set {runner_var}=false" if runner_var else ""),
        f"2. teardown_database: drop/recreate schema using {pg_image} (requires '{expected_confirmation(env_name)}')",
        f"3. deploy_and_migrate: deploy {app}, run migrations, wait for /readyz",
        "4. clerk_admin_signup_or_promote: pause once for Clerk signup or promote user ID, store platform_admin_workspace_id",
        "5. mint_platform_priming_key: mint platform-priming API key and save to 1Password via template file",
        "6. seed_model_catalogue: seed curated model catalogue and platform default model",
        f"7. sync_vault_bags: run env-ctl sync-vault for all {bag_count} admin workspace bags",
        f"8. sync_fly_secrets: run env-ctl sync-fly --env {env_name} atomically via flyctl secrets import",
        "9. enroll_runner_and_ready: mint runner token" + (f", flip {runner_var}=true, trigger deploy" if runner_var else ""),
    ]


def run_bootstrap_clean(
    manifest: dict[str, Any],
    *,
    env_name: str,
    confirmation: str | None,
    state_path: pathlib.Path | None = None,
    resume: bool = False,
    step_runner: StepRunner | None = None,
) -> dict[str, Any]:
    """Execute or resume the clean-wipe bootstrap flow with typed confirmation."""
    if env_name not in ("dev", "prod"):
        raise EnvCtlError("ERROR: bootstrap-clean supports --env dev or prod only", exit_code=2)
    env_cfg = environment_block(manifest, env_name)
    ckpt_path = state_path or default_state_path(env_name)
    state = load_state(ckpt_path, env_name) if resume else {
        "schema_version": 1,
        "env": env_name,
        "completed_steps": [],
        "updated_at": "",
    }
    completed: list[str] = list(state.get("completed_steps", []))
    runner = step_runner or _default_step_runner

    if "teardown_database" not in completed:
        wanted = expected_confirmation(env_name)
        if confirmation != wanted:
            raise EnvCtlError(
                f"refusing database wipe: pass --confirm '{wanted}' to proceed",
                exit_code=2,
            )

    executed: list[str] = []
    for step in BOOTSTRAP_STEPS:
        if step in completed:
            continue
        runner(step, manifest, env_cfg)
        completed.append(step)
        executed.append(step)
        state["completed_steps"] = completed
        save_state(ckpt_path, state)

    return {
        "env": env_name,
        "state_file": str(ckpt_path),
        "executed": executed,
        "completed_steps": completed,
    }
