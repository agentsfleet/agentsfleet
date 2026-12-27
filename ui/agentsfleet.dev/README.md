# `ui/agentsfleet.dev/`

The one-URL installer for the `agentsfleet` command-line interface (CLI), served at `https://agentsfleet.dev`.

```
curl -fsSL https://agentsfleet.dev | bash
```

This is a static site with no build step. `dist/` is committed and served by Vercel as-is.

## Layout

| Path | Purpose | Served? |
|------|---------|---------|
| `dist/install.sh` | Bash installer for Linux and macOS. Uses npm and Bun. | yes (at `/` and `/install.sh`) |
| `dist/vercel.json` | Rewrites the bare root to the installer (`/  →  /install.sh`), sets the shell content-type + 5-min cache. | config |
| `install_test.sh` | Hermetic black-box smoke tests for `dist/install.sh`. | no |
| `README.md` | This file. | no |

The Windows PowerShell installer (`install.ps1`) is a separate follow-up and is not here yet.

## What `dist/install.sh` does

1. Check for Node.js and npm, then check that Bun satisfies the CLI runtime requirement (1.5.0 or later).
2. Install the requested package with npm under the selected prefix and run the installed executable with `--version`.
3. Add the prefix to PATH and suggest `agentsfleet login` only after a successful launch.

### Environment / flags

| Knob | Effect |
|------|--------|
| `AGENTSFLEET_INSTALL` | Install prefix (default `~/.agentsfleet`). Rejected if it contains quotes/backticks/`$`/newline. |
| `bash -s v0.37.0` | Pin a CLI version (`@agentsfleet/cli@0.37.0`). |
| `bash -s -- --force` | Reinstall without the upgrade prompt. |

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | The installed command launched, or you declined the upgrade. |
| 1 | The registry or DNS was unreachable. |
| 2 | An option or version was invalid, npm failed, or the command could not launch. |
| 3 | The install prefix was invalid or unwritable. |
| 5 | Node, npm or a supported Bun version was unavailable. |

## Testing locally

```
shellcheck -s bash dist/install.sh install_test.sh   # zero warnings
bash install_test.sh                                  # hermetic — fakes npm, Node and Bun, no real install
```

`install_test.sh` builds a sandbox PATH of real coreutils plus per-scenario fakes; no real npm or
network is ever touched.

## Deploying

The served bytes are `dist/`, deployed by a **git-connected Vercel project** (`agentsfleet-agents-dev`,
framework `None`, root directory `ui/agentsfleet.dev/dist`), the same pattern as `agentsfleet-website`.
There is no deploy workflow and no CI credentials; Vercel's GitHub integration handles it:

- Open a PR touching `ui/agentsfleet.dev/**` → Vercel auto-deploys a **preview** and comments the URL.
- Merge to `main` → Vercel deploys **production** → `https://agentsfleet.dev`.

`dist/vercel.json` carries the serving config Vercel reads (the `/ → /install.sh` rewrite, the
`text/x-shellscript` content-type, and the 5-minute cache); Vercel does **not** read Cloudflare
`_redirects`/`_headers`. `make lint-shell` (shellcheck) and the `lint-agentsfleet-sh` CI job
(`install_test.sh`) gate the merge, so a broken installer can't reach `main`. The 5-minute `Cache-Control` propagates a bump
globally within minutes.

The one-time Vercel setup (project and custom domain) lives in
[`playbooks/operations/installer_deploy/`](../../playbooks/operations/installer_deploy/).
