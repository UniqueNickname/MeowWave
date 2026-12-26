#!/usr/bin/env python3
"""Windows via WSL, or a Linux workstation. Only SSH/rsync talk to the phone."""
import argparse
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

from build import build
from common import SERVICES, lock, read, token, verify_release

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent


class SSH:
    def __init__(self, path):
        config = read(path)
        self.root = config["root"]
        # Relative-to-home paths, portable between Termux device users.
        if not re.fullmatch(r"[a-zA-Z0-9._/-]+", self.root) or self.root.startswith("/") or any(
            x in ("", ".", "..") for x in self.root.split("/")
        ):
            raise ValueError("root must be a simple relative private path under remote HOME")
        host, user = config["host"], config["user"]
        if not re.fullmatch(r"[a-zA-Z0-9.:-]+", host) or host.startswith("-"):
            raise ValueError("Invalid host")
        if not re.fullmatch(r"[a-zA-Z0-9_-]+", user) or user.startswith("-"):
            raise ValueError("Invalid SSH user")
        self.destination = user + "@" + host
        self.options = ["-p", str(int(config.get("port", 8022))), "-o", "BatchMode=yes",
                        "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=10",
                        "-o", "ServerAliveInterval=10", "-o", "ServerAliveCountMax=3"]
        if config.get("ssh_config_file"):
            self.options += ["-F", str(Path(config["ssh_config_file"]).expanduser())]
        if config.get("known_hosts_file"):
            self.options += ["-o", "UserKnownHostsFile=" + str(Path(config["known_hosts_file"]).expanduser())]
        if config.get("identity_file"):
            self.options += ["-i", str(Path(config["identity_file"]).expanduser())]

    def command(self, *args, tty=False, capture=False):
        cmd = ["ssh", *self.options, *(["-t"] if tty else []), self.destination,
               shlex.join(args)]
        return subprocess.run(cmd, check=True, capture_output=capture, text=capture).stdout

    def transfer(self, source, relative):
        # --partial resumes interrupted uploads; the remote manifest is checked
        # after all bytes arrive. No --delete on actual user directories.
        remote = self.root + "/" + relative
        self.command("mkdir", "-p", remote)
        options = []
        if relative.startswith("incoming/"):
            # Serialize transfer with activation. No background deployment can
            # validate a package while rsync is still writing its bytes.
            options = ["--rsync-path", shlex.join(["flock", "-n", self.root + "/deploy.lock", "rsync"])]
        subprocess.run(["rsync", "-rlt", "--partial", "--protect-args", "--chmod=Du=rwx,Dgo=,Fu=rw,Fgo=",
                        *options, "-e", shlex.join(["ssh", *self.options]), str(source) + "/",
                        f"{self.destination}:{remote}/"], check=True)

    def manager(self, action, *options, capture=False):
        return self.command("python3", self.root + "/control/remote.py", "--root", self.root,
                     action, *options, capture=capture)

    def retrieve_snapshot(self, ident, destination):
        destination.mkdir(parents=True, exist_ok=True)
        subprocess.run(["rsync", "-rlt", "--partial", "--protect-args",
                        "-e", shlex.join(["ssh", *self.options]),
                        f"{self.destination}:{self.root}/snapshots/{token(ident)}/",
                        str(destination) + "/"], check=True)

    def init(self):
        # Never replace the controller of an installed deployment. An
        # interrupted init can retry the identical initial files.
        self.command("sh", "-c",
                     f"umask 077; mkdir -p {shlex.quote(self.root)}; "
                     f"test ! -e {shlex.quote(self.root + '/state.json')}")
        with tempfile.TemporaryDirectory() as temp:
            bundle = Path(temp)
            for name in ("common.py", "runtime.py", "guest.py", "supervise.py", "transaction.py",
                         "remote.py", "migration.py", "backup.py", "service_cli.py", "install-boot.sh", "prepare-termux.sh",
                         "runtime.example.json"):
                shutil.copyfile(HERE / name, bundle / name)
            self.transfer(bundle, "control")
        config = shlex.quote(self.root + "/config/runtime.json")
        example = shlex.quote(self.root + "/control/runtime.example.json")
        self.command("sh", "-c", f"umask 077; mkdir -p {shlex.quote(self.root + '/config')}; "
                     f"test -e {config} || cp {example} {config}")
        self.command("bash", self.root + "/control/prepare-termux.sh")
        self.manager("init")
        self.command("bash", self.root + "/control/install-boot.sh", self.root)


def main():
    parser = argparse.ArgumentParser(description="MeowWave local deployment (run from WSL/Linux)")
    parser.add_argument("action", nargs="?", default="deploy",
                        choices=("deploy", "init", "build", "status", "logs", "restart",
                                 "start", "stop", "rollback", "backup", "migrate", "restore"))
    parser.add_argument("--branch")
    parser.add_argument("--server", action="store_true")
    parser.add_argument("--storage", action="store_true")
    parser.add_argument("--config", type=Path, default=REPO / ".deploy.json")
    parser.add_argument("--cache", type=Path, default=Path(os.environ.get(
        "MEOWWAVE_DEPLOY_CACHE", Path.home() / ".cache/meowwave-deploy")))
    parser.add_argument("--package", type=Path, help="Deploy a previously built package")
    parser.add_argument("--server-dir", type=Path)
    parser.add_argument("--server-db", default="local-dev.sqlite")
    parser.add_argument("--storage-dir", type=Path)
    parser.add_argument("--source-stopped", action="store_true")
    parser.add_argument("--migration-id")
    parser.add_argument("--output", type=Path, help="Local private directory for exported backup")
    parser.add_argument("--snapshot-id", help="Resume export of an existing remote backup")
    parser.add_argument("--snapshot", type=Path, help="Authoritative snapshot to restore on a fresh host")
    parser.add_argument("--confirm-authoritative", action="store_true")
    argv = sys.argv[1:]
    if argv[:2] == ["--from-cmd", "deploy"]:
        argv = argv[2:]
    args = parser.parse_args(argv)
    selected = tuple(s for s in SERVICES if getattr(args, s)) or SERVICES
    cache = args.cache.expanduser().resolve()
    if args.action == "build":
        if args.package:
            parser.error("--package is only for deploy")
        build(REPO, cache, selected, args.branch)
        return
    if args.action == "deploy":
        package = args.package.resolve() if args.package else build(REPO, cache, selected, args.branch)
        manifest = verify_release(package)
        if args.package and (args.branch or (args.server or args.storage)
                             and set(selected) != set(manifest["services"])):
            parser.error("Prebuilt package already determines branch and services")
        remote = SSH(args.config)
        remote.transfer(package, "incoming/" + token(manifest["id"]))
        remote.manager("install", manifest["id"])
    elif args.branch or args.package:
        parser.error("--branch and --package apply only to build/deploy")
    elif args.action == "init":
        SSH(args.config).init()
    elif args.action == "backup" and args.output:
        from backup import validate_snapshot
        remote = SSH(args.config)
        ident = token(args.snapshot_id or remote.manager("backup", capture=True).strip().splitlines()[-1])
        destination = args.output.resolve() / ident
        if destination.exists() and not args.snapshot_id:
            raise ValueError("Backup destination already exists")
        remote.retrieve_snapshot(ident, destination)
        validate_snapshot(destination)
        print(f"Verified backup: {destination}")
    elif args.action == "restore":
        from backup import validate_snapshot
        if not args.snapshot or not args.confirm_authoritative:
            parser.error("restore requires --snapshot and --confirm-authoritative (fresh host only)")
        package = args.snapshot.resolve()
        validate_snapshot(package)
        remote = SSH(args.config)
        remote.transfer(package, "incoming/" + token(package.name))
        remote.manager("restore", package.name)
    elif args.action == "migrate":
        from migration import stage
        if not (args.server_dir and args.storage_dir and args.source_stopped):
            parser.error("Provide both data roots and --source-stopped after shutting down writers")
        cache.mkdir(parents=True, exist_ok=True)
        with lock(cache / "migration.lock"):
            package = stage(cache, args.server_dir, args.server_db, args.storage_dir,
                            args.migration_id)
            remote = SSH(args.config)
            remote.transfer(package, "incoming/" + package.name)
            remote.manager("import", package.name)
    else:
        SSH(args.config).manager(args.action, *("--" + s for s in selected))


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f"Deploy failed: {error}", file=sys.stderr)
        sys.exit(1)
