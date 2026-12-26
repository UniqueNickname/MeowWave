"""Entrypoint in Debian proot; credentials are read from private runtime.json."""
import os
from pathlib import Path
import sys
from runtime import Runtime

if __name__ == "__main__":
    root, service, version, expected, *extra = sys.argv[1:]
    runtime = Runtime(Path(root))
    if runtime.config_digest != expected:
        raise SystemExit("Deployment configuration changed; retry with stable configuration")
    args, env = runtime.command(service, version, extra=extra, guest=True)
    os.chdir(runtime.data[service])
    os.execve(args[0], args, env)
