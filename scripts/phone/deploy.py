"""Local Windows build + pinned OpenSSH delivery to Termux."""
import argparse
from contextlib import contextmanager
import hashlib
import io
import ipaddress
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tarfile
import time
import uuid

from bootstrap import CONFIG, HOSTS, KEY, SDK, bootstrap
from provision import provision

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = "aarch64-linux-android"
SERVICES = ("server", "storage")


@contextmanager
def local_lock():
    CONFIG.mkdir(exist_ok=True, parents=True)
    with (CONFIG / "build.lock").open("a+b") as lock:
        try:
            if os.name == "nt":
                import msvcrt
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            raise RuntimeError("Deployment in progress") from exc
        yield


def git(*args, cwd=ROOT):
    return sp.check_output(["git", *args], cwd=cwd, text=True).strip()


@contextmanager
def tree(branch):
    if not branch:
        yield ROOT
        return
    if branch.startswith("-") or not branch:
        raise ValueError("Expected local branch")
    git("check-ref-format", "refs/heads/" + branch)
    sha = git("show-ref", "--verify", "--hash", "refs/heads/" + branch)
    path = ROOT / ".tmp" / ("deploy-" + uuid.uuid4().hex)
    git("worktree", "add", "--detach", str(path), sha)
    try:
        yield path
    finally:
        git("worktree", "remove", str(path))


def build(path, services):
    ndk = Path(os.environ.get("NDK_HOME", SDK / "ndk" / "28.2.13676358"))
    tools = ndk / "toolchains/llvm/prebuilt/windows-x86_64/bin"
    cc = tools / "aarch64-linux-android29-clang.cmd"
    if not cc.exists():
        raise FileNotFoundError(cc)
    target = ROOT / "target"
    env = dict(os.environ, CC_aarch64_linux_android=str(cc),
               CXX_aarch64_linux_android=str(tools / "aarch64-linux-android29-clang++.cmd"),
               AR_aarch64_linux_android=str(tools / "llvm-ar.exe"),
               CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(cc),
               CARGO_TARGET_DIR=str(target), CARGO_PROFILE_DEV_DEBUG="0",
               CARGO_PROFILE_DEV_OPT_LEVEL="1")
    env["PATH"] = str(tools) + os.pathsep + env["PATH"]
    args = ["cargo", "build", "--locked", "--target", TARGET]
    for service in services:
        args += ["--bin", "meowwave-" + service]
    sp.run(args, cwd=path, env=env, check=True)
    return {s: target / TARGET / "debug" / ("meowwave-" + s) for s in services}


def ssh(cmd, **kwargs):
    login = (CONFIG / "target").read_text().strip()
    if not re.fullmatch(r"u0_a\d+@[\d.]+", login):
        raise ValueError("Invalid SSH target")
    options = ["ssh", "-p", "8022", "-i", str(KEY), "-o", "BatchMode=yes",
               "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=yes",
               "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15",
               "-o", f'UserKnownHostsFile="{HOSTS.as_posix()}"', login]
    return sp.run(options + [cmd], check=True, **kwargs)


def bundle(bins, revision):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz", compresslevel=2) as archive:
        hashes = []
        def add(name, content):
            entry = tarfile.TarInfo(name)
            entry.size = len(content)
            entry.mode = 0o700
            archive.addfile(entry, io.BytesIO(content))
            hashes.append(hashlib.sha256(content).hexdigest() + "  " + name)
        for name, path in bins.items():
            add(name, path.read_bytes())
            add(name + ".version", (revision + "\n").encode())
        for name in ("manage.sh", "boot.sh", "setup.sh", "watch.sh"):
            add(name, (HERE / name).read_bytes().replace(b"\r\n", b"\n"))
        add("SHA256SUMS", ("\n".join(hashes) + "\n").encode())
    return data.getvalue()


def deploy(args):
    if args.action == "init" and not (CONFIG / "target").exists():
        bootstrap()
    if args.action in ("status", "logs", "restart", "rollback", "backup"):
        ssh("cd ~/mw && bash current/manage.sh " + args.action)
        return
    if args.action == "tunnel":
        from mirror import remote
        command = remote()
        sp.run(command[:-1] + ["-N", "-o", "ExitOnForwardFailure=yes",
               "-L", "127.0.0.1:8787:127.0.0.1:8787", command[-1]], check=True)
        return
    if args.action == "import":
        from migrate import stopped
        stopped()
        ssh("cd ~/mw && bash current/manage.sh import")
        return
    host = str(ipaddress.IPv4Address((CONFIG / "target").read_text().strip().split("@")[1]))
    if args.action == "apk":
        from mobile import build_apk
        build_apk(host, ROOT)
        return
    if args.action == "init":
        ssh("export DEBIAN_FRONTEND=noninteractive; apt-get update && "
            "apt-get -y -o Dpkg::Options::=--force-confold install "
            "nginx openssl-tool ca-certificates sqlite coreutils util-linux curl tar gzip")
    services = [args.only] if args.only else SERVICES
    with tree(args.branch) as path:
        revision = git("rev-parse", "--short=12", "HEAD", cwd=path)
        if git("status", "--porcelain", cwd=path):
            revision += "-dirty"
        payload = bundle(build(path, services), revision)
    tag = time.strftime("%Y%m%d-%H%M%S") + "-" + uuid.uuid4().hex[:8]
    stage = "releases/" + tag
    action = "init" if args.action == "init" else "update"
    ssh(f"set -e; umask 077; mkdir -p ~/mw/releases; cd ~/mw; mkdir {stage}; "
        f"cd {stage}; tar xzf -; sha256sum -c SHA256SUMS; cd ../..; "
        f"nohup bash {stage}/manage.sh {action} {tag} {host} </dev/null "
        f"> {stage}/deploy.log 2>&1 & job=$!; rc=0; wait $job || rc=$?; "
        f"cat {stage}/deploy.log; exit $rc", input=payload)
    if action == "init":
        cert = ssh("cat ~/mw/tls/phone.crt", stdout=sp.PIPE).stdout
        (CONFIG / "phone.crt").write_bytes(cert)
        provision(ssh, host)
    ssh("cd ~/mw && bash current/manage.sh status")


def parse(argv):
    parser = argparse.ArgumentParser(prog="meowwave.cmd deploy")
    parser.add_argument("action", nargs="?", default="update",
                        choices=["update", "init", "status", "logs", "restart", "rollback",
                                 "backup", "apk", "import", "tunnel"])
    parser.add_argument("--branch")
    group = parser.add_mutually_exclusive_group()
    for name in SERVICES:
        group.add_argument("--" + name, dest="only", action="store_const", const=name)
    args = parser.parse_args(argv)
    if args.action != "update" and (args.only or args.branch):
        parser.error("Use --branch/--server/--storage only for updates")
    return args


if __name__ == "__main__":
    try:
        args = parse(sys.argv[2:])
        if args.action in ("status", "logs", "tunnel"):
            deploy(args)
        else:
            with local_lock():
                deploy(args)
    except (OSError, ValueError, RuntimeError, sp.CalledProcessError) as error:
        sys.exit(str(error))
