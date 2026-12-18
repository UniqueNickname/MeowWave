#!/usr/bin/env python3
"""Run the opt-in recommendation benchmarks on a single allowed Linux CPU."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time


FILTERS = {
    "retrieval": "benchmark_exact_sqlite_scan_1k_10k_100k",
    "pipeline": "benchmark_recommendation_pipeline",
    "scheduler": "benchmark_recommendation_dispatch",
}


def test_binary(root, env, offline):
    command = [
        "cargo", "test", "--locked", "-p", "meowwave-server", "--lib", "--no-run",
        "--message-format=json",
    ]
    if offline:
        command.append("--offline")
    result = subprocess.run(command, cwd=root, env=env, text=True, stdout=subprocess.PIPE, check=True)
    for line in reversed(result.stdout.splitlines()):
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if message.get("executable") and message.get("profile", {}).get("test"):
            return message["executable"]
    raise SystemExit("Cargo did not return the server test executable.")


def make_snapshot(root, path, count):
    """Create only synthetic rows in the temporary directory owned by this run."""
    snapshot = hashlib.sha256(f"meowwave synthetic benchmark {count}".encode()).hexdigest()
    with sqlite3.connect(path / f"catalog-{snapshot}.sqlite") as connection:
        connection.executescript((root / "scripts/catalog_import/schema.sql").read_text())
        connection.execute(
            "INSERT INTO manifest VALUES(1,?)",
            (json.dumps({"snapshot_id": snapshot, "format_version": 1, "state": "ready"}),),
        )
        connection.executescript(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<64) "
            "INSERT INTO artist(id,external_id) SELECT i,printf('A%021d',i) FROM n;"
        )
        connection.execute(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<?) "
            "INSERT INTO track(id,external_id,title,search_title,artist_id,unknown) "
            "SELECT i,printf('T%021d',i),'Synthetic track '||i,'synthetic track '||i,1+i%64,0 FROM n",
            (count,),
        )
        connection.execute(
            "INSERT INTO audio_features(track_id,energy,danceability) "
            "SELECT id,(id%100)/100.0,((id+50)%100)/100.0 FROM track"
        )
    (path / "current.json").write_text(json.dumps({"snapshot_id": snapshot}))


def run_case(name, cpu, root, binary, env):
    # wait4 reports just this process, excluding Cargo's compile peak.
    start = time.monotonic()
    process = subprocess.Popen(
        ["taskset", "-c", str(cpu), binary, FILTERS[name], "--ignored", "--nocapture", "--test-threads=1"],
        cwd=root, env=env,
    )
    _, status, usage = os.wait4(process.pid, 0)
    process.returncode = os.waitstatus_to_exitcode(status)
    print(
        f"case={name} wall_s={time.monotonic()-start:.3f} "
        f"user_s={usage.ru_utime:.3f} system_s={usage.ru_stime:.3f} peak_rss_kib={usage.ru_maxrss}",
        flush=True,
    )
    if process.returncode != 0:
        raise SystemExit(process.returncode)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=["all", *FILTERS], default="all")
    parser.add_argument("--cpu", type=int, help="Pin to this CPU (default: first allowed)")
    parser.add_argument("--smoke", action="store_true", help="Run only the pipeline at 1,000 vectors")
    parser.add_argument("--offline", action="store_true", help="Build from local Cargo dependencies")
    parser.add_argument("--snapshot-rows", type=int, default=0, help="Run the pipeline with a synthetic catalog of this size (up to 250,000)")
    args = parser.parse_args()
    if not 0 <= args.snapshot_rows <= 250_000:
        parser.error("snapshot rows must be between 0 and 250,000")
    allowed = os.sched_getaffinity(0)
    cpu = min(allowed) if args.cpu is None else args.cpu
    if cpu not in allowed:
        parser.error("requested CPU is not available to this process")
    root = Path(__file__).resolve().parent.parent
    env = os.environ.copy()
    env["MEOWWAVE_DEEZER_ENABLED"] = "false"
    env["MEOWWAVE_CATALOG_SERVE_LOCAL"] = "0"
    env.pop("MEOWWAVE_MUSICBRAINZ_CONTACT", None)
    env.pop("MEOWWAVE_BENCH_SMOKE", None)
    env.pop("MEOWWAVE_BENCH_CATALOG_ROWS", None)
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    env.setdefault("CARGO_INCREMENTAL", "0")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    print(f"commit={revision} cpu={cpu} build=test/unoptimized", flush=True)
    binary = test_binary(root, env, args.offline)
    cases = ["pipeline"] if args.smoke else list(FILTERS) if args.case == "all" else [args.case]
    if args.smoke:
        env["MEOWWAVE_BENCH_SMOKE"] = "1"
    for name in cases:
        if name != "pipeline" or not args.snapshot_rows:
            run_case(name, cpu, root, binary, env)
            continue
        with tempfile.TemporaryDirectory(prefix="meowwave-benchmark-") as temp:
            folder = Path(temp)
            make_snapshot(root, folder, args.snapshot_rows)
            catalog_env = env | {
                "MEOWWAVE_CATALOG_SERVE_LOCAL": "1",
                "MEOWWAVE_CATALOG_PATH": str(folder),
                "MEOWWAVE_BENCH_CATALOG_ROWS": str(args.snapshot_rows),
            }
            run_case(name, cpu, root, binary, catalog_env)



if __name__ == "__main__":
    main()
