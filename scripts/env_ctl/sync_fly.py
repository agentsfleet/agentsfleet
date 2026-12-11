"""Atomic boot-only Fly secret sync via `flyctl secrets import` stdin pipe."""

from __future__ import annotations

import json
import os
import subprocess
from typing import Any

from .manifest import (
    EnvCtlError,
    OpClient,
    RETIRED_FLY_SECRETS,
    environment_block,
    resolve_fly_secret_value,
)


def _list_existing_fly_secret_names(fly_bin: str, app: str, env: dict[str, str]) -> set[str]:
    result = subprocess.run(
        [fly_bin, "secrets", "list", "--app", app, "--json"],
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    if result.returncode != 0:
        raise EnvCtlError(f"failed to list Fly secrets for {app}")
    try:
        rows = json.loads(result.stdout or "[]")
    except json.JSONDecodeError as exc:
        raise EnvCtlError(f"malformed JSON from `flyctl secrets list`: {exc}") from exc
    return {
        str(row["Name"])
        for row in rows
        if isinstance(row, dict) and isinstance(row.get("Name"), str)
    }


def _format_import_payload(values: dict[str, str]) -> str:
    lines: list[str] = []
    for key in sorted(values):
        raw = values[key]
        if "\n" in raw or "\r" in raw:
            raise EnvCtlError(
                f"fly secret {key} contains a newline — declare transform='base64' in manifest.toml"
            )
        lines.append(f"{key}={raw}")
    return "\n".join(lines) + ("\n" if lines else "")


def run_sync_fly(
    manifest: dict[str, Any],
    *,
    env_name: str,
    stage: bool = False,
    dry_run: bool = False,
    op: OpClient | None = None,
    fly_bin: str = "flyctl",
    vault_override: str | None = None,
    app_override: str | None = None,
) -> dict[str, Any]:
    """Diff and apply boot-only Fly secrets via `flyctl secrets import` stdin."""
    if env_name not in ("dev", "prod"):
        raise EnvCtlError("ERROR: sync-fly supports --env dev or prod only", exit_code=2)
    env_cfg = environment_block(manifest, env_name)
    app = app_override or env_cfg.get("fly_app", "")
    if not app:
        raise EnvCtlError(f"environment {env_name} defines no fly_app")

    specs = manifest.get("fly_secrets", {})
    for name in sorted(specs):
        if name in RETIRED_FLY_SECRETS:
            raise EnvCtlError(f"refusing to sync retired Fly secret: {name}")

    vault = vault_override or env_cfg["vault"]
    vault_prod = manifest["environments"]["prod"]["vault"]
    client = op or OpClient()
    client.require_auth()

    resolved: dict[str, str] = {}
    for name in sorted(specs):
        resolved[name] = resolve_fly_secret_value(
            specs[name],
            op=client,
            env_name=env_name,
            vault=vault,
            vault_prod=vault_prod,
        )

    fly_env = dict(os.environ)
    existing = _list_existing_fly_secret_names(fly_bin, app, fly_env)
    desired = set(resolved)
    added = sorted(desired - existing)
    updated = sorted(desired & existing)
    retired_present = sorted(existing & RETIRED_FLY_SECRETS)

    if not dry_run:
        cmd = [fly_bin, "secrets", "import", "--app", app]
        if stage:
            cmd.append("--stage")
        payload = _format_import_payload(resolved)
        result = subprocess.run(
            cmd,
            input=payload,
            text=True,
            capture_output=True,
            env=fly_env,
            check=False,
        )
        if result.returncode != 0:
            raise EnvCtlError(f"`flyctl secrets import` failed for {app} (exit {result.returncode})")

    return {
        "app": app,
        "env": env_name,
        "staged": stage,
        "dry_run": dry_run,
        "added": added,
        "updated": updated,
        "retired_present": retired_present,
    }
