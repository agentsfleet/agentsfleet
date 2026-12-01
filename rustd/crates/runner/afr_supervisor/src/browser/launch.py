"""One sandboxed Chromium and one private DevTools connection in the guest."""

import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


def terminate(_signum, _frame):
    raise SystemExit(0)


def copy(source, destination):
    """Copy both stream halves without text or process-output framing."""
    try:
        while chunk := source.recv(shutil.COPY_BUFSIZE):
            destination.sendall(chunk)
    except OSError:
        pass
    finally:
        try:
            destination.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def serve(browser, profile, listener):
    port_file = profile / "DevToolsActivePort"
    while browser.poll() is None:
        try:
            port, resource = port_file.read_text().splitlines()
        except (FileNotFoundError, ValueError):
            time.sleep(0.01)
            continue
        print(f"{listener.getsockname()[1]} {resource}", flush=True)
        with listener.accept()[0] as host:
            with socket.create_connection(("127.0.0.1", int(port))) as devtools:
                replies = threading.Thread(target=copy, args=(devtools, host), daemon=True)
                replies.start()
                copy(host, devtools)
        return
    raise SystemExit(browser.returncode or 1)


signal.signal(signal.SIGTERM, terminate)
with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="chromium-") as path:
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as listener:
        listener.bind((socket.VMADDR_CID_ANY, socket.VMADDR_PORT_ANY))
        listener.listen(1)
        browser = subprocess.Popen(
            [
                sys.argv[1],
                "--headless",
                "--disable-gpu",
                "--no-first-run",
                "--disable-background-networking",
                "--disable-quic",
                "--no-proxy-server",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
                f"--user-data-dir={path}",
                "about:blank",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            env={**os.environ, "HOME": path, "CHROME_DEVEL_SANDBOX": sys.argv[2]},
        )
        try:
            serve(browser, Path(path), listener)
        finally:
            if browser.poll() is None:
                browser.terminate()
            browser.wait()
