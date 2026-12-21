//! The toolbox's own trials: its build reproduces, its image fits its size
//! cap, a run sees its licence notices kept and its docs dropped, and each of
//! its small tools runs once.

use std::fs;
use std::path::Path;
use std::process::Command;

use afr_engine::Engine as _;
use afr_tools::Run;
use afr_tools::catalog::RUN_COMMAND;
use bytes::Bytes;
use libtest_mimic::Failed;

use crate::lane::{Lane, id_of, isolated, toolbox_source};
use crate::release::JSON;
use crate::run::{expect, runtime, within};
use crate::tools::{answers, called, shell, shell_calls};
use crate::trials::Body;

/// Golden fixtures carrying `7294` for the in-guest PDF and Office converter trials.
const SAMPLE_PDF: &[u8] = include_bytes!("fixtures/sample.pdf");
const SAMPLE_DOCX: &[u8] = include_bytes!("fixtures/sample.docx");
const SAMPLE_XLSX: &[u8] = include_bytes!("fixtures/sample.xlsx");
const EXPECTED_MARKER: &str = "7294";

/// The toolbox with Chromium, `poppler-utils`, and `pandoc` may occupy up to
/// 500 MB, decimal, on Indy's Dec 18, 2026 decision. CI's build refuses past
/// the same number (`.github/actions/build-toolbox/action.yml`).
const IMAGE_CAP_BYTES: u64 = 500_000_000;
/// The installed tree must retain licences while excluding the other payloads.
const LICENCES: &str = r"
python3 -I - EXPECTED_PACKAGES <<'PY'
from pathlib import Path
import errno, hashlib, json, os, shutil, sys
roots = [Path('/usr/share') / name for name in ('doc', 'man', 'locale', 'info')]
copyrights = []
for root in roots:
    if not root.exists():
        continue
    for path in root.rglob('*'):
        if path.is_symlink():
            assert path.exists(), f'broken licence or directory link: {path}'
        if path.is_file():
            assert root.name == 'doc' and path.name == 'copyright', f'unstripped: {path}'
            assert path.stat().st_size > 0, f'empty licence: {path}'
            copyrights.append(path)
packages = json.loads(sys.argv[1])
assert packages and copyrights
for package in packages:
    notice = Path(package['copyright']['path'])
    assert notice == roots[0] / package['package'] / 'copyright'
    assert notice.is_file() and notice.stat().st_size > 0, f'missing licence: {notice}'
    assert hashlib.sha256(notice.read_bytes()).hexdigest() == package['copyright']['sha256'], notice
for state in ('/var/lib/dpkg', '/var/lib/apt', '/var/cache/apt', '/var/lib/perl'):
    assert not Path(state).exists(), f'removed package state remains: {state}'
assert os.statvfs('/usr').f_flag & os.ST_RDONLY
try:
    Path('/usr/toolbox-write').write_text('must fail')
except OSError as error:
    assert error.errno in (errno.EROFS, errno.EACCES, errno.EPERM), error
else:
    raise AssertionError('toolbox write succeeded')
workspace = Path('/workspace/toolbox-write')
workspace.write_text('writable workspace')
assert workspace.read_text() == 'writable workspace'
workspace.unlink()
print(f'{len(packages)} verified package notices; read-only toolbox; writable workspace')
PY
";

/// Runs each small tool once, offline: `ps` and `pgrep` find a sleeper the
/// shell started, and the others answer their version or read a file.
const SMALL_TOOLS: &str = r#"
sleep 30 &
sleeper=$!
ps -e -o pid=,comm= | grep -q "^ *$sleeper sleep$" || exit 1
[ "$(pgrep -fx 'sleep 30')" = "$sleeper" ] || exit 1
kill "$sleeper"
echo "ps and pgrep found $sleeper"
unzip -v && xz --version && bzip2 --help 2>&1 && zstd --version && file /usr/bin/git &&
  patch --version && make --version && tree --version
"#;
/// A word from each small tool's answer, in the order the step runs them.
const SMALL_TOOL_WORDS: [&str; 9] = [
    "ps and pgrep found ",
    "UnZip 6.",
    "xz (XZ Utils) ",
    "bzip2, a block-sorting file compressor",
    "Zstandard CLI",
    "/usr/bin/git: ELF 64-bit",
    "GNU patch ",
    "GNU Make ",
    "tree v",
];

/// Starts `chromium-headless-shell` with the setuid sandbox helper, proves
/// `/usr` stays `NOSUID` while the helper clears it, confirms `DevTools` answers,
/// and checks that a non-root child runs with `Seccomp: 2` and `NoNewPrivs: 1`.
const SANDBOXED_CHROMIUM: &str = r#"
python3 -I - <<'PY'
import http.client, json, os, signal, subprocess, tempfile, time
from pathlib import Path

helper, browser_bin = "/usr/lib/chromium/chrome-sandbox", "/usr/bin/chromium-headless-shell"
assert os.statvfs("/usr").f_flag & os.ST_NOSUID, "/usr must remain NOSUID"
hf = os.statvfs(helper).f_flag
assert (hf & os.ST_RDONLY) and not (hf & os.ST_NOSUID), f"bad helper mount flags: {hf:#x}"

uid = str(os.getuid())
with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="chromium-check-") as path:
    proc = subprocess.Popen(
        [
            browser_bin, "--headless", "--disable-gpu", "--no-first-run",
            "--disable-background-networking", "--disable-quic", "--no-proxy-server",
            "--remote-debugging-address=127.0.0.1", "--remote-debugging-port=0",
            f"--user-data-dir={path}", "about:blank",
        ],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        close_fds=True, start_new_session=True,
        env={**os.environ, "HOME": path, "CHROME_DEVEL_SANDBOX": helper},
    )
    try:
        port_file, deadline, port = Path(path) / "DevToolsActivePort", time.monotonic() + 15.0, None
        while time.monotonic() < deadline and port is None:
            if proc.poll() is not None:
                raise AssertionError(f"chromium exited {proc.returncode}: {proc.stderr.read().decode('utf-8', 'replace')}")
            if port_file.exists():
                lines = port_file.read_text().splitlines()
                if len(lines) >= 2:
                    try:
                        port = int(lines[0])
                        continue
                    except ValueError:
                        pass
            time.sleep(0.05)
        assert port is not None, "DevToolsActivePort never appeared"
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("GET", "/json/version")
        version = json.loads(conn.getresponse().read().decode())
        assert version.get("Browser"), f"unexpected /json/version: {version}"
        assert os.getuid() != 0, "Chromium trial must run as non-root"
        sandboxed = []
        while time.monotonic() < deadline and not sandboxed:
            for entry in Path("/proc").iterdir():
                if not entry.name.isdigit() or int(entry.name) == os.getpid():
                    continue
                try:
                    fields = dict(line.split(":", 1) for line in (entry / "status").read_text().splitlines() if ":" in line)
                except OSError:
                    continue
                uids = fields.get("Uid", "").split()
                if fields.get("Seccomp", "").strip() == "2" and fields.get("NoNewPrivs", "").strip() == "1" and len(uids) == 4 and all(u == uid for u in uids):
                    sandboxed.append(entry.name)
            if not sandboxed:
                time.sleep(0.05)
        assert sandboxed, "no non-root Chromium child running with Seccomp: 2 and NoNewPrivs: 1"
        print(f"sandboxed chromium ok: devtools={port} seccomp2_pids={len(sandboxed)}")
    finally:
        for kill in (lambda: os.killpg(proc.pid, signal.SIGKILL), proc.kill):
            try:
                kill()
            except OSError:
                pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
        if proc.stderr is not None:
            proc.stderr.close()
PY
"#;

/// Every toolbox trial, by the name the lane reports it under.
pub(crate) const TRIALS: &[(&str, Body)] = &[
    ("test_toolbox_build_is_reproducible", reproducible),
    ("test_toolbox_image_fits_its_size_cap", fits_size_cap),
    (
        "test_toolbox_keeps_copyright_and_drops_docs",
        keeps_copyright_and_drops_docs,
    ),
    ("test_toolbox_runs_its_small_tools", runs_small_tools),
    (
        "test_toolbox_launches_sandboxed_chromium",
        launches_sandboxed_chromium,
    ),
    (
        "test_toolbox_reads_a_pdf_a_docx_and_an_xlsx",
        reads_documents,
    ),
    (
        "test_toolbox_refuses_corrupt_document",
        refuses_corrupt_document,
    ),
];

fn reproducible(lane: &Lane) -> Result<(), Failed> {
    let out = tempfile::tempdir()?;
    let script = toolbox_source()
        .ok_or("the lane names no toolbox source")?
        .join("build.sh");
    let built = Command::new("bash").arg(script).arg(out.path()).output()?;
    // A failed build prints no path, and hashing the empty path reported only
    // "No such file or directory", which hid that the download had failed.
    expect(
        built.status.success(),
        format!(
            "the second build failed ({}): {}",
            built.status,
            String::from_utf8_lossy(&built.stderr).trim()
        ),
    )?;
    let path = String::from_utf8_lossy(&built.stdout).trim().to_owned();
    let second = crate::release::sha256_file(Path::new(&path))?;
    expect(
        second == lane.image.digest(),
        format!("{second} != {}", lane.image.digest()),
    )
}

fn fits_size_cap(lane: &Lane) -> Result<(), Failed> {
    let length = fs::metadata(lane.image.path())?.len();
    eprintln!("toolbox image: {length} bytes; cap: {IMAGE_CAP_BYTES} bytes");
    expect(
        length <= IMAGE_CAP_BYTES,
        format!("toolbox image is {length} bytes; cap is {IMAGE_CAP_BYTES}"),
    )
}

fn keeps_copyright_and_drops_docs(lane: &Lane) -> Result<(), Failed> {
    let release: serde_json::Value =
        serde_json::from_slice(&fs::read(lane.image.path().with_extension(JSON))?)?;
    let packages = release.get("packages").ok_or("release has no packages")?;
    let expected = serde_json::to_string(packages)?.replace('\'', "'\\''");
    let command = LICENCES.replace("EXPECTED_PACKAGES", &format!("'{expected}'"));
    let calls = [shell(&command, None)];
    let output = shell_calls(lane, "toolbox-licences", &calls)?;
    let [licences] = answers(&output)?;
    expect(
        licences.exit_code == Some(0)
            && licences.error_code.is_none()
            && licences
                .text
                .contains("verified package notices; read-only toolbox; writable workspace"),
        format!("all retained notices, stripped docs and a read-only toolbox, got {licences:?}"),
    )
}

fn runs_small_tools(lane: &Lane) -> Result<(), Failed> {
    let output = shell_calls(lane, "toolbox-small-tools", &[shell(SMALL_TOOLS, None)])?;
    let [tools] = answers(&output)?;
    expect(
        tools.exit_code == Some(0)
            && tools.error_code.is_none()
            && SMALL_TOOL_WORDS
                .iter()
                .all(|word| tools.text.contains(word)),
        format!("each small tool answers, got {tools:?}"),
    )
}

fn launches_sandboxed_chromium(lane: &Lane) -> Result<(), Failed> {
    let call = [shell(SANDBOXED_CHROMIUM, Some(20_000))];
    let output = shell_calls(lane, "toolbox-chromium", &call)?;
    let [check] = answers(&output)?;
    expect(
        check.exit_code == Some(0)
            && check.error_code.is_none()
            && check.text.contains("sandboxed chromium ok:"),
        format!("sandboxed Chromium failed in guest: {check:?}"),
    )
}

/// `pdftotext` and `pandoc` convert real PDF, `.docx`, and `.xlsx` fixtures
/// inside the guest microVM and emit the planted marker.
fn reads_documents(lane: &Lane) -> Result<(), Failed> {
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let id = id_of("toolbox-documents");
        let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
        within(sandbox, async |sandbox| {
            let agent = sandbox.agent();
            for (name, bytes) in [
                ("sample.pdf", SAMPLE_PDF),
                ("sample.docx", SAMPLE_DOCX),
                ("sample.xlsx", SAMPLE_XLSX),
            ] {
                agent.write_file(name, Bytes::from_static(bytes)).await?;
            }
            let run = Run::default();
            for (step, (label, cmd)) in (1_u64..).zip([
                ("pdf", "pdftotext /workspace/sample.pdf -"),
                ("docx", "pandoc /workspace/sample.docx -t plain"),
                ("xlsx", "pandoc /workspace/sample.xlsx -t plain"),
            ]) {
                let out = called(agent, &run, step, RUN_COMMAND.name(), &shell(cmd, None)).await?;
                expect(
                    out.exit_code == Some(0)
                        && out.error_code.is_none()
                        && out.text.contains(EXPECTED_MARKER),
                    format!("{label} converter prints {EXPECTED_MARKER}, got {out:?}"),
                )?;
            }
            Ok(())
        })
        .await
    })
}

/// Truncated garbage PDF and `.docx` inputs fail loudly with a non-zero exit
/// code, stderr diagnostics, and zero fabricated text.
fn refuses_corrupt_document(lane: &Lane) -> Result<(), Failed> {
    const CHECK_PDF: &str = "\
        if pdftotext /workspace/bad.pdf /workspace/bad.pdf.out 2>/workspace/bad.pdf.err; then exit 1; fi; \
        [ ! -s /workspace/bad.pdf.out ] || exit 1; \
        [ -s /workspace/bad.pdf.err ] || exit 1; \
        cat /workspace/bad.pdf.err";
    const CHECK_DOCX: &str = "\
        if pandoc /workspace/bad.docx -t plain -o /workspace/bad.docx.out 2>/workspace/bad.docx.err; then exit 1; fi; \
        [ ! -s /workspace/bad.docx.out ] || exit 1; \
        [ -s /workspace/bad.docx.err ] || exit 1; \
        cat /workspace/bad.docx.err";
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let id = id_of("toolbox-corrupt");
        let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
        within(sandbox, async |sandbox| {
            let agent = sandbox.agent();
            agent
                .write_file("bad.pdf", Bytes::from_static(b"%PDF-1.4\ntruncated"))
                .await?;
            agent
                .write_file("bad.docx", Bytes::from_static(b"PK\x03\x04truncated"))
                .await?;
            let run = Run::default();
            for (step, (label, cmd)) in (1_u64..).zip([("pdf", CHECK_PDF), ("docx", CHECK_DOCX)]) {
                let out = called(agent, &run, step, RUN_COMMAND.name(), &shell(cmd, None)).await?;
                expect(
                    out.exit_code == Some(0)
                        && out.error_code.is_none()
                        && !out.text.trim().is_empty(),
                    format!("corrupt {label} refused with diagnostics, got {out:?}"),
                )?;
            }
            Ok(())
        })
        .await
    })
}
