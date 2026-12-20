"""Measure the sum of macOS RSS samples for isolated OreoTerm PTY helpers only."""

import concurrent.futures
import contextlib
import json
import os
from pathlib import Path
import socket
import statistics
import subprocess
import time
import uuid

APP = Path("target/OreoTerm.app/Contents/MacOS/OreoTerm").resolve()
# 40,000 rows of 80 bytes plus CRLF. Wait for a message before and after.
OUTPUT = """read start; /usr/bin/awk 'BEGIN {for(i=0;i<40000;i++)printf "%080d\\n",i}'; echo DONE; read end"""


def attach(path):
    client = socket.socket(socket.AF_UNIX)
    client.settimeout(10)
    client.connect(path)
    assert client.recv(1) == b"\x01"
    size = int.from_bytes(client.recv(4, socket.MSG_WAITALL), "big")
    return client, client.recv(size, socket.MSG_WAITALL) if size else b""


@contextlib.contextmanager
def pane(keep):
    uid = str(uuid.uuid4())
    path = f"/private/tmp/mysftp-pty-{os.getuid()}/{uid}"
    launch = dict(program="/bin/sh", args=["-c", OUTPUT], cwd="/private/tmp", env={})
    proc = subprocess.Popen(
        [APP, "--pty-host", uid], stdin=subprocess.PIPE, stdout=subprocess.PIPE
    )
    with contextlib.ExitStack() as stack:
        try:
            proc.stdin.write(json.dumps(launch).encode())
            proc.stdin.close()
            assert proc.stdout.readline().strip() == b"ready"
            s, _ = attach(path)
            stack.enter_context(s)
            s.sendall(b"\x03" if keep else b"\x04")
            yield proc.pid, s
            if keep:
                s.close()
                time.sleep(0.05)
                s, data = attach(path)
                stack.enter_context(s)
                assert len(data) == 2 * 1024 * 1024 and data.endswith(b"DONE\r\n")
            s.sendall(b"\x00")
        finally:
            stack.close()
            try:
                proc.wait(timeout=4)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait()
                raise
            assert not Path(path).exists()


def drain(s):
    s.sendall(b"\x01\x00\x03go\n")
    tail = b""
    size = 0
    while not tail.endswith(b"DONE\r\n"):
        data = s.recv(65536)
        assert data
        tail = (tail + data)[-8:]
        size += len(data)
    assert size >= 40000 * 82


def run(keep):
    with contextlib.ExitStack() as stack:
        panes = [stack.enter_context(pane(keep)) for _ in range(8)]
        pids = ",".join(str(pid) for pid, _ in panes)

        def rss():
            raw = subprocess.check_output(["/bin/ps", "-p", pids, "-o", "rss="])
            assert len(raw.split()) == len(panes)
            return sum(map(int, raw.split())) / 1024

        idle = rss()
        samples = []
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            tasks = [pool.submit(drain, s) for _, s in panes]
            while not all(t.done() for t in tasks):
                samples.append(rss())
                time.sleep(0.01)
            for t in tasks:
                t.result()
        time.sleep(0.3)
        settled = rss()
        peak = max([settled] + samples)
    remaining = subprocess.run(
        ["/bin/ps", "-p", pids, "-o", "rss="], capture_output=True, check=False
    )
    assert remaining.returncode == 1 and not remaining.stdout.strip()
    return idle, peak, settled, sum(map(int, remaining.stdout.split())) / 1024


if __name__ == "__main__":
    for keep in [False, True]:
        rows = [run(keep) for _ in range(3)]
        print(
            "restore",
            keep,
            "idle/peak/settled/closed MiB",
            rows,
            "median",
            list(map(statistics.median, zip(*rows))),
        )
