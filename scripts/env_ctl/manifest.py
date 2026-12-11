"""Manifest loading, 1Password ref expansion, and secret transforms."""

from __future__ import annotations

import base64
import pathlib
import re
import subprocess
import tomllib
from typing import Any

RETIRED_FLY_SECRETS = frozenset(
    {
        "AUTH_SESSION_CODE_PEPPER",
        "OIDC_ISSUER",
        "POSTHOG_API_KEY",
    }
)

_PG_PORT_RE = re.compile(r"^postgres(?:ql)?://[^@/]*@[^/?]*:([0-9]+)(?:/.*)?$")
UUIDV7_RE = re.compile(
    r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"
)
API_KEY_RE = re.compile(r"^agt_t[0-9a-f]{64}$")


class EnvCtlError(RuntimeError):
    """Expected operator or validation failure with an explicit exit code."""

    def __init__(self, message: str, exit_code: int = 1) -> None:
        super().__init__(message)
        self.exit_code = exit_code


def repo_root() -> pathlib.Path:
    """Return the repository root containing `deploy/manifest.toml`."""
    return pathlib.Path(__file__).resolve().parents[2]


def default_manifest_path() -> pathlib.Path:
    """Return the default path to `deploy/manifest.toml`."""
    return repo_root() / "deploy" / "manifest.toml"


def load_manifest(path: pathlib.Path) -> dict[str, Any]:
    """Load and structurally validate `deploy/manifest.toml`."""
    if not path.is_file():
        raise EnvCtlError(f"manifest not found: {path}")
    with path.open("rb") as handle:
        data = tomllib.load(handle)
    if data.get("schema_version") != 1:
        raise EnvCtlError("unsupported manifest schema_version (expected 1)")
    for required in ("environments", "hosted", "fly_secrets", "vault_bags", "workflows"):
        if not isinstance(data.get(required), dict):
            raise EnvCtlError(f"manifest missing [{required}] table")
    return data


def environment_block(manifest: dict[str, Any], env_name: str) -> dict[str, Any]:
    """Return the environment table or raise exit code 2."""
    envs = manifest.get("environments", {})
    if env_name not in envs:
        supported = ", ".join(sorted(envs))
        raise EnvCtlError(
            f"ERROR: ENV must be one of ({supported}), got: {env_name or '<empty>'}",
            exit_code=2,
        )
    return envs[env_name]


def expand_ref(
    template: str,
    *,
    env_name: str,
    vault: str,
    vault_prod: str = "ZMB_CD_PROD",
) -> str:
    """Expand `{vault}`, `{vault_prod}`, and `{env}` placeholders in an `op://` ref."""
    return template.format(vault=vault, vault_prod=vault_prod, env=env_name)


def parse_postgres_port(url: str) -> int | None:
    """Extract the TCP port from a Postgres connection string without logging it."""
    match = _PG_PORT_RE.match(url.strip())
    return int(match.group(1)) if match else None


class OpClient:
    """Thin wrapper over the 1Password CLI (`op`) with an in-memory read cache."""

    def __init__(self, op_bin: str = "op") -> None:
        self._op_bin = op_bin
        self._cache: dict[str, str] = {}

    def require_auth(self) -> None:
        """Fail closed if `op` is unavailable or unauthenticated."""
        result = subprocess.run(
            [self._op_bin, "whoami"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
        if result.returncode != 0:
            raise EnvCtlError("1Password CLI is not authenticated (`op whoami` failed)")

    def read(self, ref: str) -> str:
        """Read a single `op://` reference, failing closed on empty or error."""
        if ref in self._cache:
            return self._cache[ref]
        result = subprocess.run(
            [self._op_bin, "read", ref],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode != 0:
            raise EnvCtlError(f"failed to read 1Password reference: {ref}")
        value = result.stdout.rstrip("\r\n")
        if not value:
            raise EnvCtlError(f"empty 1Password field: {ref}")
        self._cache[ref] = value
        return value


def resolve_fly_secret_value(
    spec: str | dict[str, Any],
    *,
    op: OpClient,
    env_name: str,
    vault: str,
    vault_prod: str,
) -> str:
    """Resolve one `[fly_secrets]` entry (raw `op://` string or transform table)."""
    if isinstance(spec, str):
        ref = expand_ref(spec, env_name=env_name, vault=vault, vault_prod=vault_prod)
        return op.read(ref)
    transform = spec.get("transform", "raw")
    if transform == "raw":
        ref = expand_ref(spec["ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
        return op.read(ref)
    if transform == "base64":
        ref = expand_ref(spec["ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
        raw = op.read(ref).encode("utf-8")
        return base64.b64encode(raw).decode("ascii")
    if transform == "basic_auth_header":
        user_ref = expand_ref(spec["user_ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
        pass_ref = expand_ref(spec["password_ref"], env_name=env_name, vault=vault, vault_prod=vault_prod)
        pair = f"{op.read(user_ref)}:{op.read(pass_ref)}".encode("utf-8")
        return f"Authorization=Basic {base64.b64encode(pair).decode('ascii')}"
    raise EnvCtlError(f"unsupported secret transform: {transform}")
