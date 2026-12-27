"""Interactive operator command using currently installed binaries and private config."""
import os
from pathlib import Path
import subprocess
import sys

from common import lock
from runtime import Runtime

if __name__ == "__main__":
    os.umask(0o077)
    root, service, action, *options = sys.argv[1:]
    runtime = Runtime(Path(root))
    with lock(runtime.root / "deploy.lock"):
        state = runtime.state()
        if state["phase"] != "stable":
            raise SystemExit("Recover deployment first using status")
        version = state["versions"][service]
        if service == "server" and action in ("bootstrap-admin", "desktop-enroll") and len(options) == 1:
            extra = [action, *options]
        elif service == "server" and action == "embedding-devices" and not options:
            extra = [action]
        elif service == "server" and action == "embedding-setup" and len(options) == 2:
            definition = Path(options[0]).resolve(strict=True)
            if runtime.root not in definition.parents or not definition.is_file():
                raise SystemExit("Place model.json inside the deployment root for proot")
            extra = [action, str(definition), options[1]]
        elif service == "storage" and action in ("check", "doctor", "pair") and not options:
            if action != "doctor" and runtime.active("storage"):
                raise SystemExit("Stop Storage before check/pair")
            extra = [action]
            if action != "doctor":
                extra += [str(runtime.data["storage"]), str(runtime.config["storage_budget"]),
                          str(runtime.config["storage_reserve"])]
            if action == "pair":
                extra.append(f'http://127.0.0.1:{runtime.config["ports"]["server"]}')
        else:
            raise SystemExit("Supported: server bootstrap-admin NAME/desktop-enroll NAME/"
                             "embedding-devices/embedding-setup MODEL DEVICE; storage check/doctor/pair")
        args, env = runtime.command(service, version, extra=extra)
        subprocess.run(args, env=env, cwd=runtime.data[service], check=True)
