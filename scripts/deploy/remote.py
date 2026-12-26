#!/usr/bin/env python3
"""SSH-side independent manager. Never invoked by an application process."""
import argparse
import os
from pathlib import Path
import sys
import subprocess

from common import SERVICES, lock
from runtime import Runtime
from transaction import Transaction


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("action", choices=("init", "install", "status", "logs", "restart",
                                            "start", "stop", "rollback", "boot", "backup", "import", "restore"))
    parser.add_argument("package", nargs="?")
    parser.add_argument("--detached", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--server", action="store_true")
    parser.add_argument("--storage", action="store_true")
    args = parser.parse_args()
    selected = tuple(s for s in SERVICES if getattr(args, s)) or SERVICES
    runtime = Runtime(args.root)
    # Initial directory creation is safe, but state initialization and every
    # mutation must happen under the same controller lock.
    if args.action == "install" and not args.detached:
        from common import token
        ident = token(args.package)
        log_path = runtime.root / "logs" / f"deploy-{ident}.log"
        with log_path.open("ab") as log:
            child = subprocess.Popen([sys.executable, __file__, "--root", str(runtime.root),
                                      "install", ident, "--detached"],
                                     stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                                     start_new_session=True, close_fds=True)
            result = child.wait()
        with log_path.open("rb") as log:
            log.seek(max(0, log_path.stat().st_size - 100000))
            print(log.read().decode("utf-8", "replace"), end="")
        sys.exit(result)
    tx = Transaction(runtime)
    if args.action == "logs":
        deploy_logs = sorted((runtime.root / "logs").glob("deploy-*.log"),
                             key=lambda p: p.stat().st_mtime)
        if deploy_logs:
            with deploy_logs[-1].open("rb") as log:
                log.seek(max(0, deploy_logs[-1].stat().st_size - 20000))
                print("--- last deployment ---")
                print(log.read().decode("utf-8", "replace"))
        for service in selected:
            path = runtime.root / "logs" / f"{service}.log"
            print(f"--- {service} ---", flush=True)
            if path.exists():
                # Bounded output even for very large log files.
                with path.open("rb") as source:
                    source.seek(max(0, path.stat().st_size - 100000))
                    print("\n".join(source.read().decode("utf-8", "replace").splitlines()[-100:]))
        return
    with lock(runtime.root / "deploy.lock"):
        runtime.initialize()
        tx.recover()
        if args.action == "init":
            print("Initialized; edit private config/runtime.json before first deployment.")
        elif args.action == "install":
            tx.install(args.package)
        elif args.action == "import":
            from migration import import_data
            import_data(runtime, args.package)
        elif args.action == "restore":
            from backup import restore_fresh
            restore_fresh(runtime, args.package)
        elif args.action == "status":
            state = runtime.state()
            for s in SERVICES:
                version = state["versions"].get(s)
                print(f"{s}: {'ready' if runtime.active(s) and runtime.probe(s) else 'stopped/unhealthy'}")
                if version:
                    m = tx.manifest(version)
                    print(f"  {m['id']}  {m['branch']} {m['commit']} dirty={m['dirty']} {m['built_at']}")
            import sqlite3
            import time
            from common import read
            from contextlib import closing
            credential = tx.key_paths()["node-credential.json"]
            if credential.exists() and runtime.db("server").exists():
                try:
                    with closing(sqlite3.connect(runtime.db("server").resolve().as_uri() + "?mode=ro", uri=True)) as db:
                        row = db.execute("SELECT last_heartbeat FROM storage_nodes WHERE id=?",
                                         (read(credential)["node_id"],)).fetchone()
                    age = int(time.time() - row[0] / 1000) if row and row[0] else None
                    print("Storage heartbeat:", f"{age}s ago" if age is not None else "not received")
                except sqlite3.Error:
                    print("Storage heartbeat: unavailable")
            print(f"state: {state['phase']}")
        elif args.action == "rollback":
            tx.rollback(selected)
        elif args.action == "backup":
            tx.backup()
        elif args.action == "boot":
            state = runtime.state()
            if any(state["wanted"].values()):
                for service in SERVICES:
                    if state["wanted"][service] and not runtime.active(service):
                        runtime.start(service, state["versions"][service])
        else:
            tx.manage(args.action, selected)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, subprocess.SubprocessError) as error:
        print(f"Deployment failed: {error}", file=sys.stderr)
        sys.exit(1)
