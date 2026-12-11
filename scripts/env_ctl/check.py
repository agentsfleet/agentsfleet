"""Read-only manifest, agentsfleetd.toml, Postgres port, and 1Password checks."""

from __future__ import annotations

import json
import pathlib
import tomllib
from typing import Any

from .manifest import (
    EnvCtlError,
    OpClient,
    RETIRED_FLY_SECRETS,
    environment_block,
    expand_ref,
    parse_postgres_port,
)


def _check_toml_parity(
    env_cfg: dict[str, Any],
    root: pathlib.Path,
    errors: list[str],
) -> None:
    toml_rel = env_cfg.get("daemon_toml", "")
    if not toml_rel:
        return
    toml_path = root / toml_rel
    if not toml_path.is_file():
        errors.append(f"daemon TOML missing: {toml_rel}")
        return
    with toml_path.open("rb") as handle:
        daemon = tomllib.load(handle)

    rt = env_cfg.get("runtime", {})
    checks = [
        ("server.api_url", daemon.get("server", {}).get("api_url"), rt.get("api_url")),
        ("server.app_url", daemon.get("server", {}).get("app_url"), rt.get("app_url")),
        ("identity.issuer", daemon.get("identity", {}).get("issuer"), rt.get("oidc_issuer")),
        ("identity.audience", daemon.get("identity", {}).get("audience"), rt.get("oidc_audience")),
        ("identity.client_id", daemon.get("identity", {}).get("client_id"), rt.get("oidc_client_id")),
        ("identity.clerk_api_base", daemon.get("identity", {}).get("clerk_api_base"), rt.get("clerk_api_base")),
        ("telemetry.otlp_endpoint", daemon.get("telemetry", {}).get("otlp_endpoint"), rt.get("otlp_endpoint")),
        ("checkpoint.storage.endpoint", daemon.get("checkpoint", {}).get("storage", {}).get("endpoint"), rt.get("r2_endpoint")),
        ("checkpoint.storage.bucket", daemon.get("checkpoint", {}).get("storage", {}).get("bucket"), rt.get("r2_bucket")),
        (
            "checkpoint.storage.credential_name",
            daemon.get("checkpoint", {}).get("storage", {}).get("credential_name"),
            rt.get("r2_credential_name"),
        ),
    ]
    for label, actual, expected in checks:
        if actual != expected:
            errors.append(f"{toml_rel} {label} drift: toml={actual!r} != manifest={expected!r}")


def _check_fly_secrets_policy(env_cfg: dict[str, Any], errors: list[str]) -> None:
    fly_secrets = env_cfg.get("fly_secrets", {})
    for secret_name in sorted(fly_secrets):
        if secret_name in RETIRED_FLY_SECRETS:
            errors.append(f"retired boot secret declared in fly_secrets: {secret_name}")


def _check_orly_burst_secrets(root: pathlib.Path, errors: list[str]) -> None:
    orly_path = root / ".orly" / "orly.json"
    if not orly_path.is_file():
        return
    with orly_path.open("r", encoding="utf-8") as handle:
        data = json.load(handle)
    burst_secrets = data.get("burst", {}).get("secrets", {})
    for retired in ("AUTH_SESSION_CODE_PEPPER", "OIDC_ISSUER", "POSTHOG_API_KEY"):
        if retired in burst_secrets:
            errors.append(f".orly/orly.json burst.secrets still names retired key: {retired}")


def _collect_op_refs(
    manifest: dict[str, Any],
    env_name: str,
    vault: str,
    vault_prod: str,
) -> list[str]:
    env_cfg = environment_block(manifest, env_name)
    refs: list[str] = []
    for spec in env_cfg.get("fly_secrets", {}).values():
        for key in ("ref", "user_ref", "password_ref"):
            if key in spec:
                refs.append(expand_ref(spec[key], env_name=env_name, vault=vault, vault_prod=vault_prod))
    for bag in manifest.get("vault_bags", {}).values():
        for template in bag.get("fields", {}).values():
            refs.append(expand_ref(template, env_name=env_name, vault=vault, vault_prod=vault_prod))
    return sorted(set(refs))


def _check_postgres_ports(
    env_cfg: dict[str, Any],
    *,
    op: OpClient,
    env_name: str,
    vault: str,
    vault_prod: str,
    errors: list[str],
) -> None:
    ports = env_cfg.get("postgres_ports", {})
    api_ref_tpl = ports.get("api_ref", "")
    mig_ref_tpl = ports.get("migrator_ref", "")
    if not api_ref_tpl or not mig_ref_tpl:
        return
    api_ref = expand_ref(api_ref_tpl, env_name=env_name, vault=vault, vault_prod=vault_prod)
    mig_ref = expand_ref(mig_ref_tpl, env_name=env_name, vault=vault, vault_prod=vault_prod)
    try:
        api_url = op.read(api_ref)
        mig_url = op.read(mig_ref)
    except EnvCtlError as exc:
        errors.append(str(exc))
        return
    if api_url == mig_url:
        errors.append("postgres api and migrator connection strings must differ")
    expected_api = int(ports["api"])
    expected_mig = int(ports["migrator"])
    api_port = parse_postgres_port(api_url)
    mig_port = parse_postgres_port(mig_url)
    if api_port != expected_api:
        errors.append(f"postgres api port must be {expected_api} (found {api_port})")
    if mig_port != expected_mig:
        errors.append(f"postgres migrator port must be {expected_mig} (found {mig_port})")


def run_check(
    manifest: dict[str, Any],
    *,
    env_name: str,
    root: pathlib.Path,
    skip_op: bool = False,
    op: OpClient | None = None,
    vault_override: str | None = None,
) -> list[str]:
    """Validate manifest, TOML parity, Postgres ports, and 1Password items."""
    env_cfg = environment_block(manifest, env_name)
    vault = vault_override or env_cfg["vault"]
    vault_prod = manifest["environments"]["prod"]["vault"]
    errors: list[str] = []

    _check_toml_parity(env_cfg, root, errors)
    _check_fly_secrets_policy(env_cfg, errors)
    _check_orly_burst_secrets(root, errors)

    if not skip_op:
        client = op or OpClient()
        client.require_auth()
        _check_postgres_ports(
            env_cfg,
            op=client,
            env_name=env_name,
            vault=vault,
            vault_prod=vault_prod,
            errors=errors,
        )
        for ref in _collect_op_refs(manifest, env_name, vault, vault_prod):
            try:
                client.read(ref)
            except EnvCtlError as exc:
                errors.append(str(exc))
    return errors
