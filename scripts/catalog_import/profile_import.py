"""Opt-in Linux measurement for the existing local importer; no dataset access beyond setup."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from config import read_catalog_config
from import_catalog import directory_from_env
from inputs import CatalogError


def sample_bytes(root):
    total = 0
    for path in root.rglob("*"):
        try:
            stat = path.stat(follow_symlinks=False)
        except FileNotFoundError:
            continue  # SQLite can remove a journal between list and stat.
        total += stat.st_blocks * 512
    return total


def free_bytes(root):
    stat = os.statvfs(root)
    return stat.f_bavail * stat.f_frsize


def run(root, address_space_mib):
    import resource  # Linux only; do not make the production importer depend on it.

    def set_limit():
        cap = address_space_mib * 2**20
        resource.setrlimit(resource.RLIMIT_AS, (cap, cap))

    importer = Path(__file__).with_name("import_catalog.py")
    started = time.monotonic()
    free_before = free_floor = free_bytes(root)
    with tempfile.TemporaryDirectory(dir=root, prefix=".audit-sqlite-") as scratch:
        env = {**os.environ, "SQLITE_TMPDIR": scratch}
        with tempfile.TemporaryFile(mode="w+", encoding="utf-8") as output:
            process = subprocess.Popen(
                [sys.executable, str(importer), "setup"],
                env=env, stdout=output,
                preexec_fn=set_limit if address_space_mib else None,
            )
            peak = 0
            try:
                while process.poll() is None:
                    peak = max(peak, sample_bytes(root))
                    free_floor = min(free_floor, free_bytes(root))
                    time.sleep(0.05)
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.wait()
            output.seek(0)
            lines = output.read().splitlines()
            if process.returncode:
                print("\n".join(lines), file=sys.stderr)
                return process.returncode
    result = json.loads(lines[-1])
    print(json.dumps({
        **result,
        "sampled_output_alloc_bytes": max(peak, sample_bytes(root)),
        "sampled_free_drop_bytes": free_before - min(free_floor, free_bytes(root)),
        "peak_rss_kib": resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
        "wall_s": round(time.monotonic() - started, 3),
    }, sort_keys=True))
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--address-space-mib", type=int, help="optional virtual-memory cap")
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("Linux only; see DEPLOYMENT.md for Windows operator checks")
    if args.address_space_mib is not None and args.address_space_mib <= 0:
        parser.error("the virtual-memory cap must be positive")
    try:
        root = directory_from_env(read_catalog_config(Path(".env")), "MEOWWAVE_CATALOG_PATH")
    except CatalogError as error:
        parser.error(str(error))
    # A fresh directory makes the sample attributable to this one generation.
    if not root.is_dir() or any(root.iterdir()):
        parser.error("set MEOWWAVE_CATALOG_PATH to a new, empty measurement directory")
    return run(root, args.address_space_mib)


if __name__ == "__main__":
    raise SystemExit(main())
