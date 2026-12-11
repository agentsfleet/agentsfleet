"""Command-line interface for `scripts/env-ctl`."""

from __future__ import annotations

import argparse
import pathlib
import sys
from typing import Sequence

from .bootstrap import describe_plan, run_bootstrap_clean
from .check import run_check
from .github_env import run_github_env
from .manifest import EnvCtlError, default_manifest_path, load_manifest, repo_root
from .sync_fly import run_sync_fly
from .sync_vault import run_sync_vault


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="env-ctl",
        description="Declarative environment check, secret sync, and bootstrap CLI.",
    )
    parser.add_argument(
        "--manifest",
        type=pathlib.Path,
        default=default_manifest_path(),
        help="Path to deploy/manifest.toml",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p_check = sub.add_parser("check", help="Validate manifest, TOML parity, ports, and 1Password items")
    p_check.add_argument("--env", required=True, choices=("dev", "prod", "local"))
    p_check.add_argument("--skip-op", action="store_true", help="Skip live 1Password reads")
    p_check.add_argument("--vault", default=None, help="Override 1Password vault name")

    p_fly = sub.add_parser("sync-fly", help="Diff and atomically import boot-only Fly secrets")
    p_fly.add_argument("--env", required=True, choices=("dev", "prod"))
    p_fly.add_argument("--stage", action="store_true", help="Stage secrets without immediate deploy")
    p_fly.add_argument("--dry-run", action="store_true", help="Print diff without calling flyctl import")
    p_fly.add_argument("--app", default=None, help="Override Fly app name")
    p_fly.add_argument("--vault", default=None, help="Override 1Password vault name")

    p_vault = sub.add_parser("sync-vault", help="Sync admin workspace vault bags idempotently")
    p_vault.add_argument("--env", required=True, choices=("dev", "prod"))
    p_vault.add_argument("--bag", action="append", default=None, help="Sync specific bag(s); omit for all")
    p_vault.add_argument("--vault", default=None, help="Override 1Password vault name")

    p_boot = sub.add_parser("bootstrap-clean", help="Resumable clean-wipe bootstrap flow")
    p_boot.add_argument("--env", required=True, choices=("dev", "prod"))
    p_boot.add_argument("--confirm", default=None, help="Typed confirmation: WIPE <ENV> DATABASE")
    p_boot.add_argument("--resume", action="store_true", help="Resume from saved non-secret checkpoint")
    p_boot.add_argument("--plan", action="store_true", help="Print bootstrap steps without executing")
    p_boot.add_argument("--state-file", type=pathlib.Path, default=None, help="Checkpoint state file path")

    p_gh = sub.add_parser("github-env", help="Load workflow secrets from manifest into $GITHUB_ENV")
    p_gh.add_argument("--workflow", required=True, help="Workflow key under [workflows.*]")
    p_gh.add_argument("--env", default=None, choices=("dev", "prod", "local"))
    p_gh.add_argument("--vault", default=None, help="Override target 1Password vault name")
    p_gh.add_argument("--vault-prod", default=None, help="Override prod 1Password vault name")
    p_gh.add_argument("--github-env", type=pathlib.Path, default=None, help="Override $GITHUB_ENV file path")
    return parser


def _dispatch(args: argparse.Namespace) -> int:
    manifest = load_manifest(args.manifest)
    if args.command == "check":
        errors = run_check(
            manifest,
            env_name=args.env,
            root=repo_root(),
            skip_op=args.skip_op,
            vault_override=args.vault,
        )
        if errors:
            for err in errors:
                print(f"✗ {err}", file=sys.stderr)
            return 1
        print(f"✓ env-ctl check passed for {args.env}")
        return 0

    if args.command == "sync-fly":
        summary = run_sync_fly(
            manifest,
            env_name=args.env,
            stage=args.stage,
            dry_run=args.dry_run,
            vault_override=args.vault,
            app_override=args.app,
        )
        mode = "dry-run" if summary["dry_run"] else ("staged" if summary["staged"] else "applied")
        print(
            f"✓ sync-fly ({mode}) app={summary['app']} "
            f"added={len(summary['added'])} updated={len(summary['updated'])}"
        )
        if summary["retired_present"]:
            print(
                "⚠ retired secrets still present on Fly (unset manually): "
                + ", ".join(summary["retired_present"]),
                file=sys.stderr,
            )
        return 0

    if args.command == "sync-vault":
        outcomes = run_sync_vault(
            manifest,
            env_name=args.env,
            bags=args.bag,
            vault_override=args.vault,
        )
        for bag_name, outcome in outcomes:
            print(f"✓ {bag_name} {outcome} in {args.env} admin workspace")
        return 0

    if args.command == "bootstrap-clean":
        if args.plan:
            for line in describe_plan(manifest, args.env):
                print(line)
            return 0
        summary = run_bootstrap_clean(
            manifest,
            env_name=args.env,
            confirmation=args.confirm,
            state_path=args.state_file,
            resume=args.resume,
        )
        print(f"✓ bootstrap-clean completed {len(summary['completed_steps'])} steps ({summary['state_file']})")
        return 0

    if args.command == "github-env":
        loaded = run_github_env(
            manifest,
            workflow=args.workflow,
            env_override=args.env,
            vault_override=args.vault,
            vault_prod_override=args.vault_prod,
            github_env_path=args.github_env,
        )
        print(f"✓ loaded {len(loaded)} manifest secrets for workflow {args.workflow}", file=sys.stderr)
        return 0

    raise EnvCtlError(f"unknown command: {args.command}", exit_code=2)


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entrypoint returning an OS exit status."""
    parser = _build_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)
    try:
        return _dispatch(args)
    except EnvCtlError as exc:
        print(str(exc), file=sys.stderr)
        return exc.exit_code
