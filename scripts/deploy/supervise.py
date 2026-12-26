"""One private supervisor per service. The loopback gate stays closed in transactions."""
import asyncio
import contextlib
import logging
from logging.handlers import RotatingFileHandler
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time

from common import atomic, lock, read
from runtime import Runtime


async def pipe(source, destination):
    try:
        while data := await source.read(65536):
            destination.write(data)
            await destination.drain()
        if destination.can_write_eof():
            destination.write_eof()
    except (OSError, asyncio.CancelledError):
        pass


async def gate(runtime, service, stopping):
    async def accept(client, writer):
        other = None
        try:
            state = runtime.state()
            intent = read(runtime.intent_path(service))
            if (state["phase"] != "stable" or stopping.is_set()
                    or state["versions"].get(service) != intent.get("version")
                    or not state["wanted"].get(service)):
                return
            backend, other = await asyncio.open_connection(
                "127.0.0.1", runtime.config["internal_ports"][service]
            )
            tasks = [asyncio.create_task(pipe(client, other)),
                     asyncio.create_task(pipe(backend, writer))]
            # Half close works for streaming; stop closes all streams on exit.
            await asyncio.gather(*tasks)
        except (OSError, ValueError):
            pass
        finally:
            writer.close()
            if other:
                other.close()

    listener = await asyncio.start_server(accept, "127.0.0.1", runtime.config["ports"][service])
    marker = runtime.root / "run" / f"{service}.listening"
    marker.touch()
    try:
        async with listener:
            while not stopping.is_set():
                await asyncio.sleep(0.1)
    finally:
        marker.unlink(missing_ok=True)


def terminate(child):
    if child.poll() is not None:
        return
    with contextlib.suppress(ProcessLookupError):
        os.killpg(child.pid, signal.SIGTERM)
    try:
        child.wait(timeout=45)
    except subprocess.TimeoutExpired:
        with contextlib.suppress(ProcessLookupError):
            os.killpg(child.pid, signal.SIGKILL)
        child.wait(timeout=10)


def supervise(root, service):
    runtime = Runtime(root)
    with lock(root / "run" / f"{service}.lock"):
        marker = root / "run" / f"{service}.listening"
        marker.unlink(missing_ok=True)
        log = logging.getLogger(service)
        log.setLevel(logging.INFO)
        handler = RotatingFileHandler(root / "logs" / f"{service}.log",
                                      maxBytes=5 * 1024 * 1024, backupCount=4)
        log.addHandler(handler)
        stopping = threading.Event()
        signal.signal(signal.SIGTERM, lambda *_: stopping.set())
        signal.signal(signal.SIGINT, lambda *_: stopping.set())
        def run_gate():
            try:
                asyncio.run(gate(runtime, service, stopping))
            except Exception:
                stopping.set()
                log.exception("Gate failed")
        gate_thread = threading.Thread(target=run_gate, daemon=True)
        gate_thread.start()
        intent = runtime.intent_path(service)
        def wanted():
            return not stopping.is_set() and read(intent).get("running") is True
        try:
            while wanted():
                spec = read(intent)
                if spec["config_digest"] != runtime.config_digest:
                    raise RuntimeError("Configuration changed before supervisor startup")
                version = spec["version"]
                args, env = runtime.command(service, version)
                child = subprocess.Popen(args, cwd=runtime.data[service], env=env,
                                         stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                         stderr=subprocess.STDOUT, start_new_session=True)
                child_path = root / "run" / f"{service}.child.json"
                atomic(child_path, {"pgid": child.pid})
                def capture(process):
                    with process.stdout:
                        while chunk := process.stdout.readline(8192):
                            log.info(chunk.decode("utf-8", "replace").rstrip())
                thread = threading.Thread(target=capture, args=(child,), daemon=True)
                thread.start()
                try:
                    while wanted() and child.poll() is None:
                        time.sleep(0.2)
                finally:
                    terminate(child)
                    thread.join(timeout=3)
                    try:
                        os.killpg(child.pid, 0)
                    except ProcessLookupError:
                        child_path.unlink(missing_ok=True)
                    else:
                        # Keep evidence; controller refuses destructive recovery.
                        stopping.set()
                # Repeated start failures never spin continuously.
                if wanted():
                    log.warning("Process exited; retrying in 3 seconds")
                    stopping.wait(3)
        finally:
            stopping.set()
            gate_thread.join(timeout=2)
            marker.unlink(missing_ok=True)


if __name__ == "__main__":
    os.umask(0o077)
    supervise(Path(sys.argv[1]), sys.argv[2])
