"""Exercise both app SSH launch paths against three temporary loopback-only sshd processes."""

from pathlib import Path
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
def lab():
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
        aliases = ["edge", "middle", "target"]
        cfg = d / "config"
        config = f"""Host *
    User {user}
    IdentityAgent none
    IdentitiesOnly yes
    IdentityFile {key}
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
AuthorizedKeysFile {key}.pub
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
        except:
            for log in d.glob("log*"):
                print(log.read_text()[-480:])
            raise


if __name__ == "__main__":
    with lab() as (d, cfg, ports):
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
