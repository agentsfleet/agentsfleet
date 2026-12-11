"""Idempotent admin workspace vault bag sync driven by `deploy/manifest.toml`."""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
from typing import Any

from .manifest import (
    API_KEY_RE,
    EnvCtlError,
    OpClient,
    UUIDV7_RE,
    environment_block,
    expand_ref,
)


def _require_approvals(environ: dict[str, str]) -> None:
    if environ.get("ALLOW_VAULT_READS", "0") != "1":
        raise EnvCtlError(
            "ERROR: 1Password vault read approval required. Set ALLOW_VAULT_READS=1."
        )
    if environ.get("ALLOW_PLATFORM_SECRET_WRITES", "0") != "1":
        raise EnvCtlError(
            "ERROR: platform-secret write approval required. "
            "Set ALLOW_PLATFORM_SECRET_WRITES=1 after Indy approves the target."
        )


def _build_bag_data(
    bag_spec: dict[str, Any],
    *,
    op: OpClient,
    env_name: str,
    vault: str,
    vault_prod: str,
) -> dict[str, str]:
    data: dict[str, str] = {}
    for json_key, template in bag_spec.get("fields", {}).items():
        ref = expand_ref(template, env_name=env_name, vault=vault, vault_prod=vault_prod)
        data[json_key] = op.read(ref)
    for json_key, literal in bag_spec.get("literals", {}).items():
        data[json_key] = str(literal)
    return data


def _write_curl_config(work_dir: pathlib.Path, api_key: str) -> pathlib.Path:
    curl_cfg = work_dir / "curl.conf"
    fd = os.open(curl_cfg, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        handle.write("fail\nsilent\nshow-error\n")
        handle.write(f'header = "Authorization: Bearer {api_key}"\n')
        handle.write('header = "Content-Type: application/json"\n')
    return curl_cfg


def _curl_list_secrets(
    curl_bin: str,
    curl_cfg: pathlib.Path,
    secrets_url: str,
    work_dir: pathlib.Path,
) -> set[str]:
    list_file = work_dir / "list.json"
    result = subprocess.run(
        [curl_bin, "--config", str(curl_cfg), "--output", str(list_file), secrets_url],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        raise EnvCtlError(f"failed to list admin workspace secrets (curl exit {result.returncode})")
    try:
        parsed = json.loads(list_file.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise EnvCtlError(f"malformed JSON from admin workspace secret list: {exc}") from exc
    return {
        str(item["name"])
        for item in parsed.get("secrets", [])
        if isinstance(item, dict) and isinstance(item.get("name"), str)
    }


def _curl_upsert_bag(
    *,
    curl_bin: str,
    curl_cfg: pathlib.Path,
    secrets_url: str,
    bag_name: str,
    data: dict[str, str],
    exists: bool,
    work_dir: pathlib.Path,
) -> str:
    payload_file = work_dir / f"payload-{bag_name}.json"
    response_file = work_dir / f"response-{bag_name}.json"
    method = "PUT" if exists else "POST"
    endpoint = f"{secrets_url}/{bag_name}" if exists else secrets_url
    body: dict[str, Any] = {"data": data} if exists else {"name": bag_name, "data": data}

    fd = os.open(payload_file, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(body, handle, sort_keys=True)

    result = subprocess.run(
        [
            curl_bin,
            "--config",
            str(curl_cfg),
            "--request",
            method,
            "--data-binary",
            f"@{payload_file}",
            "--output",
            str(response_file),
            endpoint,
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        raise EnvCtlError(f"failed to sync vault bag {bag_name} (curl exit {result.returncode})")
    try:
        resp = json.loads(response_file.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise EnvCtlError(f"malformed response syncing vault bag {bag_name}: {exc}") from exc
    if resp.get("name") != bag_name:
        raise EnvCtlError(f"API response name mismatch syncing vault bag {bag_name}")
    return "replaced" if exists else "created"


def run_sync_vault(
    manifest: dict[str, Any],
    *,
    env_name: str,
    bags: list[str] | None = None,
    op: OpClient | None = None,
    curl_bin: str = "curl",
    environ: dict[str, str] | None = None,
    vault_override: str | None = None,
) -> list[tuple[str, str]]:
    """Sync one or all declared admin workspace vault bags idempotently."""
    env_map = environ if environ is not None else dict(os.environ)
    _require_approvals(env_map)

    if env_name not in ("dev", "prod"):
        raise EnvCtlError("ERROR: ENV must be dev or prod", exit_code=2)
    env_cfg = environment_block(manifest, env_name)
    all_bags = manifest.get("vault_bags", {})
    target_bags = bags if bags else sorted(all_bags)
    for name in target_bags:
        if name not in all_bags:
            raise EnvCtlError(f"ERROR: unsupported platform secret: {name}", exit_code=2)

    vault = vault_override or env_cfg["vault"]
    vault_prod = manifest["environments"]["prod"]["vault"]
    api_base = str(env_cfg["runtime"]["api_url"]).rstrip("/")

    client = op or OpClient()
    client.require_auth()

    admin_cfg = env_cfg["admin"]
    api_key_ref = expand_ref(admin_cfg["api_key_ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
    ws_id_ref = expand_ref(admin_cfg["workspace_id_ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
    api_key = client.read(api_key_ref)
    workspace_id = client.read(ws_id_ref)

    if not API_KEY_RE.match(api_key):
        raise EnvCtlError("ERROR: agentsfleet-admin/api-key is missing or malformed")
    if not UUIDV7_RE.match(workspace_id):
        raise EnvCtlError("ERROR: agentsfleet-admin/platform_admin_workspace_id is not UUIDv7")

    work_dir = pathlib.Path(tempfile.mkdtemp(prefix="env-ctl-vault-"))
    os.chmod(work_dir, 0o700)
    try:
        curl_cfg = _write_curl_config(work_dir, api_key)
        secrets_url = f"{api_base}/v1/workspaces/{workspace_id}/secrets"
        existing = _curl_list_secrets(curl_bin, curl_cfg, secrets_url, work_dir)
        outcomes: list[tuple[str, str]] = []
        for bag_name in target_bags:
            data = _build_bag_data(
                all_bags[bag_name],
                op=client,
                env_name=env_name,
                vault=vault,
                vault_prod=vault_prod,
            )
            outcome = _curl_upsert_bag(
                curl_bin=curl_bin,
                curl_cfg=curl_cfg,
                secrets_url=secrets_url,
                bag_name=bag_name,
                data=data,
                exists=bag_name in existing,
                work_dir=work_dir,
            )
            existing.add(bag_name)
            outcomes.append((bag_name, outcome))
        return outcomes
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)
