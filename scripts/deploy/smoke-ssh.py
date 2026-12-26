#!/usr/bin/env python3
"""Real OpenSSH + rsync transport against a loopback-only disposable SSH fixture.
Requires paramiko in the test Python environment. No phone or real credentials.
"""
import argparse
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import threading
import time

import paramiko

from common import atomic, read, verify_release
from host import SSH
from runtime import Runtime
from test_deploy import ports

HERE = Path(__file__).parent


class Server(paramiko.ServerInterface):
    def __init__(self, client_key, home):
        self.client_key = client_key
        self.home = home

    def check_auth_publickey(self, username, key):
        return paramiko.AUTH_SUCCESSFUL if username == "fixture" and key == self.client_key else paramiko.AUTH_FAILED

    def get_allowed_auths(self, username):
        return "publickey"

    def check_channel_request(self, kind, chanid):
        return paramiko.OPEN_SUCCEEDED if kind == "session" else paramiko.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED

    def check_channel_exec_request(self, channel, command):
        def run():
            # This server is reachable only from the isolated test runner and
            # accepts solely its generated private key, never production keys.
            env = dict(os.environ, HOME=str(self.home))
            proc = subprocess.Popen(["/bin/sh", "-c", command.decode()], cwd=self.home, env=env,
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            def receive():
                try:
                    while data := channel.recv(65536):
                        proc.stdin.write(data)
                        proc.stdin.flush()
                except (OSError, EOFError):
                    pass
                finally:
                    proc.stdin.close()
            def transmit(source, send):
                try:
                    while data := source.read1(65536):
                        send(data)
                except (OSError, EOFError):
                    pass
                finally:
                    source.close()
            threads = [threading.Thread(target=receive, daemon=True),
                       threading.Thread(target=transmit, args=(proc.stdout, channel.sendall), daemon=True),
                       threading.Thread(target=transmit, args=(proc.stderr, channel.sendall_stderr), daemon=True)]
            for thread in threads:
                thread.start()
            code = proc.wait()
            for thread in threads[1:]:
                thread.join(timeout=10)
            channel.send_exit_status(code)
            channel.shutdown_write()
            channel.close()
        threading.Thread(target=run, daemon=True).start()
        return True


def smoke(root, package, qemu, sysroot):
    remote_home = root / "remote"
    remote_home.mkdir()
    deployment = remote_home / "meowwave"
    deployment.mkdir(mode=0o700)
    (deployment / "control").mkdir()
    for path in HERE.glob("*.py"):
        shutil.copyfile(path, deployment / "control" / path.name)
    (deployment / "config").mkdir()
    runtime = read(HERE / "runtime.example.json")
    runtime.update(runtime="linux", emulator=[str(qemu), "-L", str(sysroot)], health_timeout=180,
                   server_env={"MEOWWAVE_DEEZER_ENABLED": "false", "MEOWWAVE_LRCLIB_ENABLED": "false"})
    runtime["ports"], runtime["internal_ports"] = ports()
    atomic(deployment / "config/runtime.json", runtime)
    r = Runtime(deployment)
    r.initialize()
    client_key = paramiko.RSAKey.generate(2048)
    client_path = root / "client_key"
    client_key.write_private_key_file(str(client_path))
    client_path.chmod(0o600)
    host_key = paramiko.RSAKey.generate(2048)
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    port = listener.getsockname()[1]
    hosts = root / "known_hosts"
    hosts.write_text(f"[127.0.0.1]:{port} {host_key.get_name()} {host_key.get_base64()}\n")
    connection = root / "connection.json"
    atomic(connection, {"host": "127.0.0.1", "port": port, "user": "fixture",
                        "root": "meowwave", "identity_file": str(client_path),
                        "known_hosts_file": str(hosts), "ssh_config_file": "/dev/null"})
    transports = []
    def accept():
        while True:
            try:
                sock, _ = listener.accept()
            except OSError:
                return
            transport = paramiko.Transport(sock)
            transports.append(transport)
            transport.add_server_key(host_key)
            transport.start_server(server=Server(client_key, remote_home))
    threading.Thread(target=accept, daemon=True).start()
    try:
        # Keep a reference to channels until close: Paramiko transport holds
        # only weak references. A collector also handles consecutive connections.
        channels = []
        def collect():
            while True:
                for transport in transports[:]:
                    if transport.is_active():
                        ch = transport.accept(timeout=0.01)
                        if ch:
                            channels.append(ch)
                time.sleep(0.01)
        threading.Thread(target=collect, daemon=True).start()
        remote = SSH(connection)
        partial = deployment / "incoming" / package.name
        partial.mkdir()
        (partial / "meowwave-server").write_bytes((package / "meowwave-server").read_bytes()[:32768])
        remote.transfer(package, "incoming/" + package.name)
        verify_release(deployment / "incoming" / package.name)
        remote.manager("install", package.name)
        remote.manager("status")
        assert r.probe("server")
        assert r.state()["versions"] == {"server": package.name, "storage": package.name}
        from backup import validate_snapshot
        backup_id = remote.manager("backup", capture=True).strip().splitlines()[-1]
        local = root / backup_id
        remote.retrieve_snapshot(backup_id, local)
        validate_snapshot(local)
        print("SSH host verification, resumed rsync upload, remote checksum, real ARM64 startup "
              "and verified snapshot export passed.")
    finally:
        r.stop()
        listener.close()
        for transport in transports:
            transport.close()


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--qemu", type=Path, required=True)
    parser.add_argument("--sysroot", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mw-ssh-smoke-") as directory:
        smoke(Path(directory), args.package.resolve(), args.qemu.resolve(), args.sysroot.resolve())
