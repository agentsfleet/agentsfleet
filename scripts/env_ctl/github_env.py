"""GitHub Actions manifest secret loader (`::add-mask::` + heredoc `$GITHUB_ENV`)."""

from __future__ import annotations

import os
import pathlib
import secrets
import sys
from typing import Any, TextIO

from .manifest import EnvCtlError, OpClient, environment_block, expand_ref


def _mask_lines(value: str, stdout: TextIO) -> None:
    """Mask every non-empty line so multiline PEM keys never leak in GitHub logs."""
    for line in value.splitlines():
        if line:
            stdout.write(f"::add-mask::{line}\n")


def _write_github_env_entry(handle: TextIO, key: str, value: str) -> None:
    delimiter = f"ENVCTL_EOF_{secrets.token_hex(12)}"
    while delimiter in value:
        delimiter = f"ENVCTL_EOF_{secrets.token_hex(12)}"
    handle.write(f"{key}<<{delimiter}\n{value}\n{delimiter}\n")


def run_github_env(
    manifest: dict[str, Any],
    *,
    workflow: str,
    env_override: str | None = None,
    vault_override: str | None = None,
    vault_prod_override: str | None = None,
    github_env_path: pathlib.Path | None = None,
    stdout: TextIO | None = None,
    op: OpClient | None = None,
) -> list[str]:
    """Resolve workflow secrets from `deploy/manifest.toml` into `$GITHUB_ENV`."""
    workflows = manifest.get("workflows", {})
    if workflow not in workflows:
        supported = ", ".join(sorted(workflows))
        raise EnvCtlError(
            f"unknown workflow {workflow!r} in manifest (supported: {supported})",
            exit_code=2,
        )
    wf_cfg = workflows[workflow]
    env_name = env_override or str(wf_cfg.get("env", ""))
    env_cfg = environment_block(manifest, env_name)
    vault = vault_override or env_cfg["vault"]
    vault_prod = vault_prod_override or manifest["environments"]["prod"]["vault"]

    target_path = github_env_path or (
        pathlib.Path(os.environ["GITHUB_ENV"]) if "GITHUB_ENV" in os.environ else None
    )
    if target_path is None:
        raise EnvCtlError("GITHUB_ENV is unset (pass --github-env or run inside GitHub Actions)")

    client = op or OpClient()
    out = stdout if stdout is not None else sys.stdout
    loaded: list[str] = []
    secret_specs: dict[str, str] = wf_cfg.get("secrets", {})

    with target_path.open("a", encoding="utf-8") as env_handle:
        for key in sorted(secret_specs):
            ref = expand_ref(
                secret_specs[key],
                env_name=env_name,
                vault=vault,
                vault_prod=vault_prod,
            )
            value = client.read(ref)
            _mask_lines(value, out)
            _write_github_env_entry(env_handle, key, value)
            loaded.append(key)
    out.flush()
    return loaded
