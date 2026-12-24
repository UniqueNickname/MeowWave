"""Pre-copy Windows Storage into an inactive Termux import directory."""
from pathlib import Path
import hashlib
import subprocess as sp
import sys
import tarfile
import time

from bootstrap import CONFIG, KEY, HOSTS


def remote(usb=False):
    target = (CONFIG / "target").read_text().strip()
    user, host = target.split("@")
    cmd = ["ssh", "-i", str(KEY), "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes",
           "-o", "StrictHostKeyChecking=yes", "-o", f'UserKnownHostsFile="{HOSTS.as_posix()}"',
           "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=20"]
    if usb:
        return cmd + ["-p", "18022", "-o", f"HostKeyAlias=[{host}]:8022", user + "@127.0.0.1"]
    return cmd + ["-p", "8022", target]


def files(root):
    for path in root.rglob("*"):
        if path.is_symlink() or path.is_junction():
            raise ValueError("Links in storage are unsupported")
        rel = path.relative_to(root)
        if rel.parts[0] == "temporary" or rel.as_posix() in {
            "storage.lock", "storage.sqlite", "storage.sqlite-wal", "storage.sqlite-shm",
            "node-credential.json"
        }:
            continue
        if path.is_file():
            yield path, rel.as_posix()


def copy(root, usb):
    ssh = remote(usb)
    cmd = "umask 077; mkdir -p ~/mw/incoming/storage && cd ~/mw/incoming/storage"
    info = sp.check_output(ssh + [cmd + " && find . -type f -printf '%s %P\\0'"])
    sizes = dict()
    for entry in info.decode().split("\0"):
        if entry:
            size, name = entry.split(" ", 1)
            sizes[name] = int(size)
    start = time.monotonic()
    count = total = 0
    with sp.Popen(ssh + [cmd + " && tar xf -"], stdin=sp.PIPE) as proc:
        with tarfile.open(fileobj=proc.stdin, mode="w|", bufsize=1024*1024) as tar:
            for path, name in files(root):
                size = path.stat().st_size
                if sizes.get(name) == size:
                    continue
                tar.add(path, arcname=name, recursive=False)
                total += size
                count += 1
                if count % 50 == 0:
                    print(count, total // 1000000, "MB", round(time.monotonic()-start), "s", flush=True)
        proc.stdin.close()
        if proc.wait():
            raise RuntimeError("Transfer interrupted; rerun mirror")
    print("Copied", count, "files", total, "bytes", flush=True)


def verify(root, usb):
    with sp.Popen(remote(usb) + ["cd ~/mw/incoming/storage && sha256sum --quiet -c -"],
                  stdin=sp.PIPE) as proc:
        for path, name in files(root):
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            proc.stdin.write(f"{digest}  {name}\n".encode())
        proc.stdin.close()
        if proc.wait():
            raise RuntimeError("Storage verification failed")
    print("All file hashes match")


if __name__ == "__main__":
    action = {"copy": copy, "verify": verify}[sys.argv[1]]
    action(Path(sys.argv[2]).resolve(strict=True), "--usb" in sys.argv)
