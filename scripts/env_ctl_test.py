#!/usr/bin/env python3
"""Unit tests for `scripts/env-ctl` and `scripts/env_ctl/*` (M270_001 §5)."""

from __future__ import annotations

import base64
import io
import json
import os
import pathlib
import stat
import sys
import tempfile
import textwrap
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from env_ctl.bootstrap import BOOTSTRAP_STEPS, expected_confirmation, run_bootstrap_clean
from env_ctl.check import run_check
from env_ctl.github_env import run_github_env
from env_ctl.manifest import EnvCtlError, OpClient, load_manifest
from env_ctl.sync_fly import run_sync_fly
from env_ctl.sync_vault import run_sync_vault


class FakeOpClient(OpClient):
    """In-memory 1Password double returning deterministic secret values."""

    def __init__(self, values: dict[str, str], *, authed: bool = True) -> None:
        super().__init__(op_bin="op-unused")
        self._values = dict(values)
        self._authed = authed

    def require_auth(self) -> None:
        if not self._authed:
            raise EnvCtlError("not authenticated")

    def read(self, ref: str) -> str:
        if ref not in self._values or not self._values[ref]:
            raise EnvCtlError(f"empty 1Password field: {ref}")
        return self._values[ref]


def _write_fixture_manifest(tmp: pathlib.Path, *, include_all_17: bool = True) -> pathlib.Path:
    bags_block = """
[vault_bags.github-app.fields]
app_id = "op://{vault}/github-app/app_id"
app_slug = "op://{vault}/github-app/app_slug"
client_id = "op://{vault}/github-app/client_id"
client_secret = "op://{vault}/github-app/client_secret"
private_key_pem = "op://{vault}/github-app/private_key_pem"
webhook_secret = "op://{vault}/github-app/webhook_secret"

[vault_bags.slack-app.fields]
client_id = "op://{vault}/slack-app/client_id"
client_secret = "op://{vault}/slack-app/client_secret"
signing_secret = "op://{vault}/slack-app/signing_secret"

[vault_bags.linear-app.fields]
client_id = "op://{vault}/linear-app/client_id"
client_secret = "op://{vault}/linear-app/client_secret"
signing_secret = "op://{vault}/linear-app/signing_secret"

[vault_bags.jira-app.fields]
client_id = "op://{vault}/jira-app/client_id"
client_secret = "op://{vault}/jira-app/client_secret"

[vault_bags.zoho-app.fields]
client_id = "op://{vault}/zoho-app/client_id"
client_secret = "op://{vault}/zoho-app/client_secret"

[vault_bags.notion-mcp-app.fields]
client_id = "op://{vault}/notion-mcp-app/client_id"
client_secret = "op://{vault}/notion-mcp-app/client_secret"

[vault_bags.sentry-mcp-app.fields]
client_id = "op://{vault}/sentry-mcp-app/client_id"
client_secret = "op://{vault}/sentry-mcp-app/client_secret"

[vault_bags.smtp-relay.fields]
host = "op://{vault}/smtp-relay/host"
port = "op://{vault}/smtp-relay/port"
username = "op://{vault}/smtp-relay/username"
password = "op://{vault}/smtp-relay/password"
from_address = "op://{vault}/smtp-relay/from_address"

[vault_bags.memory-openai.fields]
api_key = "op://{vault}/mem0/openai-api-key"

[vault_bags.posthog-analytics.fields]
api_key = "op://{vault}/posthog-{env}/credential"

[vault_bags.approval-signing.fields]
webhook_secret = "op://{vault}/approval-signing-secret/credential"

[vault_bags.typesafe.fields]
api_key = "op://{vault}/typesafe/credential"

[vault_bags.cloudflare-r2.fields]
access_key_id = "op://{vault}/cloudflare-r2/access-key-id"
secret_access_key = "op://{vault}/cloudflare-r2/secret-access-key"

[vault_bags.parallel.fields]
api_key = "op://{vault}/parallel/credential"

[vault_bags.exa.fields]
api_key = "op://{vault}/exa/credential"

[vault_bags.blazeinfer.fields]
api_key = "op://{vault}/blazeinfer/credential"

[vault_bags.blazeinfer.literals]
provider = "blazeinfer"

[vault_bags.openrouter.fields]
api_key = "op://{vault}/openrouter-api-token/credential"

[vault_bags.openrouter.literals]
provider = "openrouter"
""" if include_all_17 else """
[vault_bags.posthog-analytics.fields]
api_key = "op://{vault}/posthog-{env}/credential"
"""

    content = textwrap.dedent(
        f"""\
        schema_version = 1
        pg_image = "pgvector/pgvector:1.0.0-pg19"

        [environments.dev]
        vault = "ZMB_CD_DEV"
        fly_app = "agentsfleetd-dev"
        fly_org = "agentsfleet-dev"
        fly_config = "deploy/fly/agentsfleetd-dev/fly.toml"
        daemon_toml = "agentsfleetd-dev.toml"
        runner_ready_var = "DEV_RUNNER_READY"

        [environments.dev.runtime]
        api_url = "https://api-dev.agentsfleet.net"
        app_url = "https://app-dev.agentsfleet.net"
        oidc_issuer = "https://winning-wombat-65.clerk.accounts.dev"
        oidc_audience = "https://api-dev.agentsfleet.net"
        oidc_client_id = "Ky3rjdwV1MnwI7wU"
        clerk_api_base = "https://api.clerk.com/v1"
        otlp_endpoint = "http://otelcol-dev.internal:4318"
        r2_endpoint = "https://r2.example.test"
        r2_bucket = "checkpoints-dev"
        r2_credential_name = "cloudflare-r2"

        [environments.dev.postgres_ports]
        api = 6432
        migrator = 5432
        api_ref = "op://{{vault}}/planetscale-dev/api-connection-string"
        migrator_ref = "op://{{vault}}/planetscale-dev/migrator-connection-string"

        [environments.dev.admin]
        api_key_ref = "op://{{vault}}/agentsfleet-admin/api-key"
        workspace_id_ref = "op://{{vault}}/agentsfleet-admin/platform_admin_workspace_id"

        [environments.dev.fly_secrets]
        DATABASE_URL_API = {{ ref = "op://{{vault}}/planetscale-dev/api-connection-string" }}
        DATABASE_URL_MIGRATOR = {{ ref = "op://{{vault}}/planetscale-dev/migrator-connection-string" }}
        RUNNER_STREAM_TLS_CERT_BASE64 = {{ ref = "op://{{vault}}/agentsfleet-runner-stream/certificate-chain", transform = "base64" }}
        OTEL_EXPORTER_OTLP_HEADERS = {{ transform = "basic_auth_header", user_ref = "op://{{vault}}/grafana-dev/instance-id", password_ref = "op://{{vault}}/grafana-dev/api-key" }}

        [environments.prod]
        vault = "ZMB_CD_PROD"
        fly_app = "agentsfleetd-prod"
        daemon_toml = ""

        [environments.prod.runtime]
        api_url = "https://api.agentsfleet.net"
        app_url = "https://app.agentsfleet.net"
        oidc_issuer = "https://clerk.agentsfleet.net"
        oidc_audience = "https://api.agentsfleet.net"
        oidc_client_id = "Kj9XtVqWFE7AqIU4"
        clerk_api_base = "https://api.clerk.com/v1"
        otlp_endpoint = "http://otelcol-prod.internal:4318"
        r2_endpoint = "https://r2.example.test"
        r2_bucket = "checkpoints-prod"
        r2_credential_name = "cloudflare-r2"

        [environments.prod.postgres_ports]
        api = 6432
        migrator = 5432
        api_ref = ""
        migrator_ref = ""

        [environments.prod.admin]
        api_key_ref = ""
        workspace_id_ref = ""

        [environments.prod.fly_secrets]
        {bags_block}

        [workflows.deploy-dev-fly]
        env = "dev"
        [workflows.deploy-dev-fly.secrets]
        CLERK_SECRET_KEY = "op://{{vault}}/clerk-dev/secret-key"
        RUNNER_STREAM_PRIVATE_KEY = "op://{{vault}}/agentsfleet-runner-stream/private-key"
        """
    )
    manifest_path = tmp / "manifest.toml"
    manifest_path.write_text(content, encoding="utf-8")
    return manifest_path


def _write_matching_daemon_toml(tmp: pathlib.Path, *, client_id: str = "Ky3rjdwV1MnwI7wU") -> None:
    (tmp / "agentsfleetd-dev.toml").write_text(
        textwrap.dedent(
            f"""\
            [server]
            api_url = "https://api-dev.agentsfleet.net"
            app_url = "https://app-dev.agentsfleet.net"

            [identity]
            issuer = "https://winning-wombat-65.clerk.accounts.dev"
            audience = "https://api-dev.agentsfleet.net"
            client_id = "{client_id}"
            clerk_api_base = "https://api.clerk.com/v1"

            [telemetry]
            otlp_endpoint = "http://otelcol-dev.internal:4318"

            [checkpoint.storage]
            endpoint = "https://r2.example.test"
            bucket = "checkpoints-dev"
            credential_name = "cloudflare-r2"
            """
        ),
        encoding="utf-8",
    )


class EnvCtlTests(unittest.TestCase):
    def test_check_detects_port_drift_and_missing_items(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = pathlib.Path(raw_tmp)
            manifest = load_manifest(_write_fixture_manifest(tmp, include_all_17=False))
            _write_matching_daemon_toml(tmp)

            clean_op = FakeOpClient(
                {
                    "op://ZMB_CD_DEV/planetscale-dev/api-connection-string": "postgres://api:pw@host:6432/db",
                    "op://ZMB_CD_DEV/planetscale-dev/migrator-connection-string": "postgres://mig:pw@host:5432/db",
                    "op://ZMB_CD_DEV/agentsfleet-runner-stream/certificate-chain": "CERT",
                    "op://ZMB_CD_DEV/grafana-dev/instance-id": "12345",
                    "op://ZMB_CD_DEV/grafana-dev/api-key": "glc_key",
                    "op://ZMB_CD_DEV/posthog-dev/credential": "phc_dev",
                }
            )
            self.assertEqual(run_check(manifest, env_name="dev", root=tmp, op=clean_op), [])

            # Swapped Postgres ports (5432 vs 6432) and missing PostHog item.
            bad_op = FakeOpClient(
                {
                    "op://ZMB_CD_DEV/planetscale-dev/api-connection-string": "postgres://api:pw@host:5432/db",
                    "op://ZMB_CD_DEV/planetscale-dev/migrator-connection-string": "postgres://mig:pw@host:6432/db",
                    "op://ZMB_CD_DEV/agentsfleet-runner-stream/certificate-chain": "CERT",
                    "op://ZMB_CD_DEV/grafana-dev/instance-id": "12345",
                    "op://ZMB_CD_DEV/grafana-dev/api-key": "glc_key",
                }
            )
            _write_matching_daemon_toml(tmp, client_id="DRIFTED_ID")
            errors = run_check(manifest, env_name="dev", root=tmp, op=bad_op)
            joined = "\n".join(errors)
            self.assertIn("identity.client_id drift", joined)
            self.assertIn("postgres api port must be 6432 (found 5432)", joined)
            self.assertIn("postgres migrator port must be 5432 (found 6432)", joined)
            self.assertIn("posthog-dev/credential", joined)

    def test_sync_fly_pipes_stdin_and_leaks_zero_secrets(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = pathlib.Path(raw_tmp)
            manifest = load_manifest(_write_fixture_manifest(tmp, include_all_17=False))
            sentinel_api = "postgres://api:SENTINEL_API_SECRET@db.example:6432/app"
            sentinel_cert = "-----BEGIN CERTIFICATE-----\nSENTINEL_CERT_LINE\n-----END CERTIFICATE-----"
            sentinel_grafana = "SENTINEL_GRAFANA_KEY"

            argv_log = tmp / "fly_argv.log"
            stdin_log = tmp / "fly_stdin.log"
            fly_stub = tmp / "flyctl"
            fly_stub.write_text(
                textwrap.dedent(
                    f"""\
                    #!/usr/bin/env python3
                    import pathlib, sys
                    pathlib.Path({str(argv_log)!r}).open("a").write(" ".join(sys.argv[1:]) + "\\n")
                    if sys.argv[1:3] == ["secrets", "list"]:
                        print('[{{"Name":"DATABASE_URL_API"}},{{"Name":"AUTH_SESSION_CODE_PEPPER"}}]')
                        raise SystemExit(0)
                    if sys.argv[1:3] == ["secrets", "import"]:
                        pathlib.Path({str(stdin_log)!r}).write_text(sys.stdin.read())
                        raise SystemExit(0)
                    raise SystemExit(1)
                    """
                ),
                encoding="utf-8",
            )
            fly_stub.chmod(stat.S_IRWXU)

            op = FakeOpClient(
                {
                    "op://ZMB_CD_DEV/planetscale-dev/api-connection-string": sentinel_api,
                    "op://ZMB_CD_DEV/planetscale-dev/migrator-connection-string": "postgres://mig:pw@db.example:5432/app",
                    "op://ZMB_CD_DEV/agentsfleet-runner-stream/certificate-chain": sentinel_cert,
                    "op://ZMB_CD_DEV/grafana-dev/instance-id": "42",
                    "op://ZMB_CD_DEV/grafana-dev/api-key": sentinel_grafana,
                }
            )
            summary = run_sync_fly(
                manifest,
                env_name="dev",
                stage=True,
                op=op,
                fly_bin=str(fly_stub),
            )

            argv_text = argv_log.read_text(encoding="utf-8")
            stdin_text = stdin_log.read_text(encoding="utf-8")
            summary_json = json.dumps(summary)
            for secret in (sentinel_api, "SENTINEL_CERT_LINE", sentinel_grafana):
                self.assertNotIn(secret, argv_text)
                self.assertNotIn(secret, summary_json)

            self.assertIn(f"DATABASE_URL_API={sentinel_api}", stdin_text)
            expected_cert_b64 = base64.b64encode(sentinel_cert.encode("utf-8")).decode("ascii")
            self.assertIn(f"RUNNER_STREAM_TLS_CERT_BASE64={expected_cert_b64}", stdin_text)
            expected_basic = base64.b64encode(f"42:{sentinel_grafana}".encode("utf-8")).decode("ascii")
            self.assertIn(f"OTEL_EXPORTER_OTLP_HEADERS=Authorization=Basic {expected_basic}", stdin_text)
            self.assertEqual(summary["retired_present"], ["AUTH_SESSION_CODE_PEPPER"])

    def test_sync_vault_all_17_bags_and_approval_gate(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = pathlib.Path(raw_tmp)
            manifest = load_manifest(_write_fixture_manifest(tmp, include_all_17=True))
            self.assertEqual(len(manifest["vault_bags"]), 17)

            # Refuses missing write approval.
            with self.assertRaises(EnvCtlError) as ctx:
                run_sync_vault(
                    manifest,
                    env_name="dev",
                    environ={"ALLOW_VAULT_READS": "1"},
                )
            self.assertIn("write approval required", str(ctx.exception))

            captured_payloads = tmp / "payloads.jsonl"
            curl_stub = tmp / "curl"
            curl_stub.write_text(
                textwrap.dedent(
                    f"""\
                    #!/usr/bin/env python3
                    import json, pathlib, sys
                    args = sys.argv[1:]
                    method = "GET"
                    output = ""
                    payload_path = ""
                    url = ""
                    i = 0
                    while i < len(args):
                        if args[i] == "--request":
                            method = args[i + 1]; i += 2
                        elif args[i] == "--output":
                            output = args[i + 1]; i += 2
                        elif args[i] == "--data-binary":
                            payload_path = args[i + 1].lstrip("@"); i += 2
                        elif args[i] == "--config":
                            i += 2
                        else:
                            url = args[i]; i += 1
                    if method == "GET":
                        pathlib.Path(output).write_text(json.dumps({{"secrets": [{{"name": "posthog-analytics"}}]}}))
                        raise SystemExit(0)
                    body = json.loads(pathlib.Path(payload_path).read_text())
                    name = body.get("name") or url.rsplit("/", 1)[-1]
                    record = {{"method": method, "name": name, "keys": sorted(body["data"].keys()), "data": body["data"]}}
                    with pathlib.Path({str(captured_payloads)!r}).open("a") as fh:
                        fh.write(json.dumps(record) + "\\n")
                    pathlib.Path(output).write_text(json.dumps({{"name": name}}))
                    """
                ),
                encoding="utf-8",
            )
            curl_stub.chmod(stat.S_IRWXU)

            op_values: dict[str, str] = {
                "op://ZMB_CD_DEV/agentsfleet-admin/api-key": "agt_t" + ("a" * 64),
                "op://ZMB_CD_DEV/agentsfleet-admin/platform_admin_workspace_id": "0190f5a2-4b2d-7c11-8d5e-2a5f31d98210",
            }
            for bag in manifest["vault_bags"].values():
                for tpl in bag.get("fields", {}).values():
                    ref = tpl.format(vault="ZMB_CD_DEV", env="dev")
                    op_values[ref] = "secret-val"

            outcomes = run_sync_vault(
                manifest,
                env_name="dev",
                op=FakeOpClient(op_values),
                curl_bin=str(curl_stub),
                environ={"ALLOW_VAULT_READS": "1", "ALLOW_PLATFORM_SECRET_WRITES": "1"},
            )
            self.assertEqual(len(outcomes), 17)
            self.assertIn(("posthog-analytics", "replaced"), outcomes)
            self.assertIn(("github-app", "created"), outcomes)

            records = {
                row["name"]: row
                for row in (
                    json.loads(line)
                    for line in captured_payloads.read_text(encoding="utf-8").splitlines()
                )
            }
            self.assertEqual(records["posthog-analytics"]["method"], "PUT")
            self.assertEqual(records["posthog-analytics"]["keys"], ["api_key"])
            self.assertEqual(records["openrouter"]["data"]["provider"], "openrouter")
            self.assertEqual(records["blazeinfer"]["data"]["provider"], "blazeinfer")
            self.assertEqual(
                records["github-app"]["keys"],
                ["app_id", "app_slug", "client_id", "client_secret", "private_key_pem", "webhook_secret"],
            )

    def test_bootstrap_clean_resume_points_and_typed_confirm(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = pathlib.Path(raw_tmp)
            manifest = load_manifest(_write_fixture_manifest(tmp, include_all_17=False))
            state_file = tmp / "bootstrap-dev.json"

            # Wrong confirmation refused before running any step.
            with self.assertRaises(EnvCtlError) as ctx:
                run_bootstrap_clean(
                    manifest,
                    env_name="dev",
                    confirmation="YES",
                    state_path=state_file,
                    step_runner=lambda *_: None,
                )
            self.assertEqual(ctx.exception.exit_code, 2)
            self.assertFalse(state_file.exists())

            # First run fails on step 5 (`mint_platform_priming_key`).
            first_seen: list[str] = []

            def fail_midway(step: str, _m: dict, _e: dict) -> None:
                first_seen.append(step)
                if step == "mint_platform_priming_key":
                    raise EnvCtlError("simulated network outage")

            with self.assertRaises(EnvCtlError):
                run_bootstrap_clean(
                    manifest,
                    env_name="dev",
                    confirmation=expected_confirmation("dev"),
                    state_path=state_file,
                    step_runner=fail_midway,
                )
            self.assertEqual(first_seen, list(BOOTSTRAP_STEPS[:5]))

            # Checkpoint file contains zero secrets and records steps 1..4 only.
            saved_text = state_file.read_text(encoding="utf-8")
            saved = json.loads(saved_text)
            self.assertEqual(saved["completed_steps"], list(BOOTSTRAP_STEPS[:4]))
            self.assertNotIn("agt_t", saved_text)

            # Resume executes ONLY steps 5..9 without re-wiping database or re-asking wipe confirm.
            resumed_seen: list[str] = []
            summary = run_bootstrap_clean(
                manifest,
                env_name="dev",
                confirmation=None,
                state_path=state_file,
                resume=True,
                step_runner=lambda step, _m, _e: resumed_seen.append(step),
            )
            self.assertEqual(resumed_seen, list(BOOTSTRAP_STEPS[4:]))
            self.assertEqual(summary["completed_steps"], list(BOOTSTRAP_STEPS))

    def test_github_env_masks_multiline_secrets(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = pathlib.Path(raw_tmp)
            manifest = load_manifest(_write_fixture_manifest(tmp, include_all_17=False))
            gh_env = tmp / "github_env"
            stdout = io.StringIO()
            multiline_fixture = (
                "SYNTHETIC-MULTILINE-HEADER\nLINE_ONE_VALUE\nLINE_TWO_VALUE\nSYNTHETIC-MULTILINE-FOOTER"
            )
            op = FakeOpClient(
                {
                    "op://ZMB_CD_DEV/clerk-dev/secret-key": "fixture-clerk-secret-value",
                    "op://ZMB_CD_DEV/agentsfleet-runner-stream/private-key": multiline_fixture,
                }
            )
            loaded = run_github_env(
                manifest,
                workflow="deploy-dev-fly",
                github_env_path=gh_env,
                stdout=stdout,
                op=op,
            )
            self.assertEqual(loaded, ["CLERK_SECRET_KEY", "RUNNER_STREAM_PRIVATE_KEY"])

            out_lines = stdout.getvalue().splitlines()
            self.assertIn("::add-mask::fixture-clerk-secret-value", out_lines)
            self.assertIn("::add-mask::SYNTHETIC-MULTILINE-HEADER", out_lines)
            self.assertIn("::add-mask::LINE_ONE_VALUE", out_lines)
            self.assertIn("::add-mask::LINE_TWO_VALUE", out_lines)
            self.assertIn("::add-mask::SYNTHETIC-MULTILINE-FOOTER", out_lines)

            env_content = gh_env.read_text(encoding="utf-8")
            self.assertIn("CLERK_SECRET_KEY<<ENVCTL_EOF_", env_content)
            self.assertIn("RUNNER_STREAM_PRIVATE_KEY<<ENVCTL_EOF_", env_content)
            self.assertIn(multiline_fixture, env_content)


if __name__ == "__main__":
    unittest.main()
