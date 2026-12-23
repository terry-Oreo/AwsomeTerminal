"""Exercise both app SSH launch paths against three temporary loopback-only sshd processes."""

from pathlib import Path
import socketserver, threading, json, sys, uuid, shutil, shlex
import subprocess as sp, tempfile, socket, time, os, contextlib, pwd

ip = "127.0.0.1"


def port():
    with socket.socket() as s:
        s.bind((ip, 0))
        return s.getsockname()[1]


def run(*cmd):
    return sp.run(
        cmd, check=True, stdout=sp.PIPE, stderr=sp.PIPE, text=True, timeout=15
    )


def up(n):
    with socket.socket() as s:
        s.settimeout(0.15)
        return s.connect_ex((ip, n)) == 0


def until(f):
    for _ in range(100):
        if f():
            return
        time.sleep(0.03)
    raise RuntimeError("timeout")


@contextlib.contextmanager
def lab(certificate=False, agent=False):
    with tempfile.TemporaryDirectory(
        prefix="oreo-ssh-", dir=Path("target").resolve()
    ) as td, contextlib.ExitStack() as clean:
        d = Path(td)
        key = d / "id"
        host = d / "host"
        known = d / "known"
        for k in [key, host]:
            run("/usr/bin/ssh-keygen", "-t", "ed25519", "-q", "-N", "", "-f", k)
        ports = [port() for _ in range(3)]
        known.write_text(
            "".join(f"[{ip}]:{p} " + (d / "host.pub").read_text() for p in ports)
        )
        user = pwd.getpwuid(os.getuid()).pw_name
        authorization = f"AuthorizedKeysFile {key}.pub"
        cert_option = ""
        if certificate:
            ca = d / "user-ca"
            run("/usr/bin/ssh-keygen", "-t", "ed25519", "-q", "-N", "", "-f", ca)
            run("/usr/bin/ssh-keygen", "-q", "-s", ca, "-I", "oreoterm-test",
                "-n", user, "-V", "-1m:+5m", d / "id.pub")
            cert = d / "separate-user-cert.pub"
            (d / "id-cert.pub").rename(cert)
            authorization = f"AuthorizedKeysFile none\nTrustedUserCAKeys {ca}.pub"
            cert_option = f"CertificateFile {cert}"
        identity_agent = "none"
        if agent:
            # Only add the generated key to our own agent. Remove the file so
            # a successful test must have used the agent to sign the challenge.
            identity_agent = d / "agent.sock"
            proc = sp.Popen(["/usr/bin/ssh-agent", "-D", "-a", identity_agent],
                            stdout=sp.DEVNULL)
            clean.callback(proc.wait, timeout=5)
            clean.callback(proc.terminate)
            until(lambda: identity_agent.exists() or proc.poll() is not None)
            sp.run(["/usr/bin/ssh-add", key], check=True, timeout=5,
                   env={"SSH_AUTH_SOCK": str(identity_agent), "APPLE_SSH_ADD_BEHAVIOR": "openssh"})
            key.unlink()
            key = d / "id.pub"
        aliases = ["edge", "middle", "target"]
        cfg = d / "config"
        config = f"""Host *
    User {user}
    IdentityAgent {identity_agent}
    IdentitiesOnly yes
    IdentityFile {key}
    {cert_option}
    UserKnownHostsFile {known}
    GlobalKnownHostsFile /dev/null
    StrictHostKeyChecking yes
    ConnectTimeout 4
    BatchMode yes
"""
        for i, p in enumerate(ports):
            config += f"Host {aliases[i]}\n HostName {ip}\n Port {p}\n"
            server = d / f"server{i}"
            server.write_text(
                f"""ListenAddress 127.0.0.1
Port {p}
PidFile {d}/pid{i}
HostKey {host}
{authorization}
PasswordAuthentication no
KbdInteractiveAuthentication no
AuthenticationMethods publickey
AllowUsers {user}
AllowTcpForwarding yes
GatewayPorts no
AllowAgentForwarding no
X11Forwarding no
UsePAM no
Subsystem sftp internal-sftp
LogLevel INFO
"""
            )
            log = clean.enter_context((d / f"log{i}").open("w+"))
            proc = sp.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", server], stderr=log)

            def stop(p=proc):
                if p.poll() is None:
                    p.terminate()
                p.wait(timeout=5)

            clean.callback(stop)
            until(lambda: proc.poll() is not None or up(p))
            if proc.poll() is not None:
                raise RuntimeError((d / f"log{i}").read_text())
        cfg.write_text(
            config + f" ProxyJump {user}@edge:{ports[0]},middle:{ports[1]}\n"
        )
        try:
            yield d, cfg, ports
        except Exception:
            for log in d.glob("log*"):
                print(log.read_text()[-480:])
            raise


@contextlib.contextmanager
def terminal(cfg, alias, command=None):
    """Use the shipped PTY protocol, including an explicit pane-close message."""
    app = Path("target/OreoTerm.app/Contents/MacOS/OreoTerm").resolve()
    session_id = str(uuid.uuid4())
    path = f"/private/tmp/mysftp-pty-{os.getuid()}/{session_id}"
    launch = dict(
        program="/usr/bin/ssh",
        args=["-t", "-F", str(cfg), "--", alias],
        cwd=str(cfg.parent),
        env={"LC_ALL": "C", "TERM": "xterm-256color"},
    )
    if command is not None:
        launch["args"].append(command)
    with sp.Popen(
        [app, "--pty-host", session_id], stdin=sp.PIPE, stdout=sp.PIPE
    ) as process:
        process.stdin.write(json.dumps(launch).encode())
        process.stdin.close()
        assert process.stdout.readline().strip() == b"ready"
        with socket.socket(socket.AF_UNIX) as stream:
            stream.settimeout(10)
            stream.connect(path)
            assert stream.recv(1) == b"\x01"
            replay = int.from_bytes(stream.recv(4, socket.MSG_WAITALL), "big")
            output = stream.recv(replay, socket.MSG_WAITALL) if replay else b""
            try:
                yield stream, output
            finally:
                with contextlib.suppress(OSError):
                    stream.sendall(b"\x00")
                try:
                    process.wait(timeout=6)
                except sp.TimeoutExpired:
                    process.kill()
                    process.wait()
                    raise
                assert not Path(path).exists()


def tmux_reattach(cfg):
    binary = shutil.which("tmux")
    if not binary:
        raise RuntimeError("--tmux requires a local tmux installation")
    # Use a private tmux server, independent of the developer's normal sessions.
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        tmux = [binary, "-S", str(Path(tmp) / "sock"), "-f", "/dev/null"]
        session = "oreoterm-test"
        marker = "Oreo-" + uuid.uuid4().hex
        command = "exec " + shlex.join(tmux + ["new-session", "-A", "-s", session])
        run(*tmux, "new-session", "-d", "-s", session,
            f"printf '{marker}'; exec /bin/sleep 60")
        try:
            pid = run(*tmux, "display-message", "-p", "#{pane_pid}").stdout
            for _ in range(2):
                with terminal(cfg, "edge", command) as (stream, output):
                    until(lambda: run(*tmux, "list-clients").stdout.strip())
                    # Screen redraws can split the marker across arbitrary escape sequences.
                    assert output or stream.recv(4096)
                    assert marker in run(*tmux, "capture-pane", "-p").stdout
                    assert run(*tmux, "display-message", "-p", "#{pane_pid}").stdout == pid
                until(lambda: not run(*tmux, "list-clients").stdout.strip())
            print("SSH disconnect and tmux reattach preserved the original process and screen")
        finally:
            sp.run([*tmux, "kill-server"], timeout=5, check=False)


def check_forward(port_number, dest, socks=False):
    with socket.create_connection((ip, port_number), timeout=3) as client:
        if socks:
            client.sendall(b"\x05\x01\x00")
            assert client.recv(2, socket.MSG_WAITALL) == b"\x05\x00"
            client.sendall(
                b"\x05\x01\x00\x01" + socket.inet_aton(ip) + dest.to_bytes(2, "big")
            )
            assert client.recv(10, socket.MSG_WAITALL)[:2] == b"\x05\x00"
        client.sendall(b"oreo")
        assert client.recv(4, socket.MSG_WAITALL) == b"oreo"


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        data = self.request.recv(4, socket.MSG_WAITALL)
        if data:
            self.request.sendall(data)


def tunnels(cfg):
    original = cfg.read_text()
    with socketserver.ThreadingTCPServer((ip, 0), Echo) as echo:
        threading.Thread(target=echo.serve_forever, daemon=True).start()
        dest = echo.server_address[1]
        try:
            for alias in ("edge", "target"):
                local, remote, dynamic = port(), port(), port()
                listeners = [local, remote, dynamic]
                cfg.write_text(
                    original
                    + f"""
Host {alias}
 SessionType none
 LocalForward {ip}:{local} {ip}:{dest}
 RemoteForward {ip}:{remote} {ip}:{dest}
 DynamicForward {ip}:{dynamic}
"""
                )
                with terminal(cfg, alias):
                    until(lambda: all(up(n) for n in listeners))
                    for n in listeners:
                        check_forward(n, dest, n == dynamic)
                until(lambda: not any(up(n) for n in listeners))
                print(alias, "local, remote, SOCKS5 and pane-close cleanup OK")
            for kind in ("LocalForward", "RemoteForward", "DynamicForward"):
                endpoint = "" if kind == "DynamicForward" else f" {ip}:{dest}"
                cfg.write_text(
                    original
                    + f"""
Host target
 SessionType none
 {kind} {ip}:{dest}{endpoint}
"""
                )
                with terminal(cfg, "target") as (stream, output):
                    while data := stream.recv(4096):
                        output += data
                    assert (
                        b"forward" in output.lower() and str(dest).encode() in output
                    ), output
                print(kind, "occupied listener reported OK")
        finally:
            echo.shutdown()
            cfg.write_text(original)


if __name__ == "__main__":
    with lab(certificate="--certificate" in sys.argv, agent="--agent" in sys.argv) as (d, cfg, ports):
        if "--tmux" in sys.argv:
            tmux_reattach(cfg)
            sys.exit(0)
        if "--editing" in sys.argv:
            sp.run(
                ["cargo", "test", "--locked", "-p", "app-gpui", "--bin", "app-gpui",
                 "ssh_keeps_original_keys", "--", "--ignored"],
                env={**os.environ, "OREOTERM_TEST_SSH_CONFIG": str(cfg)},
                check=True,
                timeout=120,
            )
            sys.exit(0)
        if "--tunnels" in sys.argv:
            tunnels(cfg)
            sys.exit(0)
        (d / "fixture.txt").write_text("only for this test")
        sp.run(
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "proto-sftp",
                "--test",
                "sftp_integration",
                "openssh_loopback_round_trip",
                "--",
                "--ignored",
            ],
            env={**os.environ, "OREOTERM_TEST_SSH_CONFIG": str(cfg)},
            check=True,
            timeout=120,
        )
