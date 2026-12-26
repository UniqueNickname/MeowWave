"""Service processes and configuration, independent of MeowWave itself."""
import http.client
import json
import os
from pathlib import Path
import stat
import sys
import time

from common import SERVICES, atomic, digest, read, token, lock


class Runtime:
    def __init__(self, root):
        self.root = root.resolve()
        if stat.S_IMODE(self.root.stat().st_mode) & 0o077:
            raise ValueError("Deployment root must be private (chmod 700)")
        self.config_path = self.root / "config" / "runtime.json"
        self.config = read(self.config_path)
        self.config_digest = digest(self.config_path)
        self.state_path = self.root / "state.json"
        self.data = {}
        for service in SERVICES:
            path = Path(self.config["data"][service]).expanduser()
            path = (self.root / path).resolve()
            blocked = [self.root / x for x in ("control", "config", "releases", "incoming",
                                               "snapshots", "logs", "run")]
            if path == self.root or path in self.root.parents or any(
                path == p or p in path.parents or path in p.parents for p in blocked
            ):
                raise ValueError("Data directory overlaps deployment infrastructure")
            self.data[service] = path
        a, b = self.data.values()
        if a == b or a in b.parents or b in a.parents:
            raise ValueError("Service data directories overlap")
        ports = [self.config[k][s] for k in ("ports", "internal_ports") for s in SERVICES]
        if len(set(ports)) != 4 or any(type(p) is not int or not 1024 <= p <= 65535 for p in ports):
            raise ValueError("Choose four distinct unprivileged ports")
        if self.config["runtime"] not in ("proot", "linux"):
            raise ValueError("Unknown runtime")
        for field in ("storage_budget", "storage_reserve"):
            value = self.config[field]
            if type(value) is not int or value < (1 if field == "storage_budget" else 0):
                raise ValueError("Invalid Storage capacity")
        for field in ("env", "server_env", "storage_env"):
            if any(not k.startswith("MEOWWAVE_") or not isinstance(v, str)
                   for k, v in self.config.get(field, {}).items()):
                raise ValueError("Only string MEOWWAVE_ entries are permitted in runtime env")
        self.layout = {k: self.config[k] for k in ("runtime", "ports", "internal_ports")}
        self.layout["data"] = {s: str(path) for s, path in self.data.items()}
        self.layout["distro"] = self.config.get("distro", "debian")
        self.timeout = int(self.config.get("health_timeout", 120))
        if not 5 <= self.timeout <= 1800:
            raise ValueError("Invalid readiness timeout")

    def initialize(self):
        for name in ("run", "logs", "releases", "incoming", "snapshots"):
            (self.root / name).mkdir(mode=0o700, exist_ok=True)
        if self.state_path.exists():
            state = self.state()
            stable = state if state["phase"] == "stable" else state["previous"]
            if stable.get("versions") and stable.get("layout") != self.layout:
                raise ValueError("Installed data/port layout changed; restore runtime.json before managing")
        for directory in self.data.values():
            directory.mkdir(mode=0o700, parents=True, exist_ok=True)
        if not self.state_path.exists():
            atomic(self.state_path, {"phase": "stable", "versions": {}, "history": [],
                                     "wanted": {s: False for s in SERVICES}})

    def state(self):
        return read(self.state_path)

    def db(self, service):
        return self.data[service] / ("server.sqlite" if service == "server" else "storage.sqlite")

    def release(self, version):
        return self.root / "releases" / token(version)

    def command(self, service, version, database=None, storage_root=None, extra=None, guest=False):
        data = self.data[service]
        binary = self.release(version) / f"meowwave-{service}"
        env = {k: v for k, v in os.environ.items() if not k.startswith("MEOWWAVE_")}
        env.update(self.config.get("env", {}))
        env.update(self.config.get(service + "_env", {}))
        # Never inherit Windows/local-development paths or allow arbitrary data pointers.
        env["MEOWWAVE_DB_PATH"] = str(database or self.db("server"))
        env["MEOWWAVE_BIND"] = "127.0.0.1:" + str(self.config["internal_ports"]["server"])
        address = "127.0.0.1:" + str(self.config["internal_ports"]["storage"])
        args = [str(binary)]
        if service == "storage":
            args += ["serve", str(storage_root or data), str(self.config["storage_budget"]),
                     str(self.config["storage_reserve"]), address]
        if extra is not None:
            args = [str(binary)] + extra
        if self.config["runtime"] == "proot" and not guest:
            distro = token(self.config.get("distro", "debian"))
            # Same absolute paths on both sides: no guessing Termux HOME inside Debian.
            binds = [self.root] + [path for path in self.data.values()
                                   if self.root not in path.parents]
            prefix = ["proot-distro", "login"]
            for path in binds:
                if ":" in str(path):
                    raise ValueError("Colon in bind path")
                prefix += ["--bind", f"{path}:{path}"]
            # Guest loads private configuration from disk, never from process
            # arguments (which could expose credentials).
            args = prefix + [distro, "--", "/usr/bin/python3", str(Path(__file__).with_name("guest.py")),
                             str(self.root), service, version, self.config_digest, *args[1:]]
        elif self.config["runtime"] == "linux" and self.config.get("emulator"):
            emulator = self.config["emulator"]
            if not isinstance(emulator, list) or not all(isinstance(x, str) for x in emulator):
                raise ValueError("Invalid emulator command")
            args = emulator + args
        return args, env

    def intent_path(self, service):
        return self.root / "run" / f"{service}.json"

    def active(self, service):
        try:
            with lock(self.root / "run" / f"{service}.lock"):
                return False
        except BlockingIOError:
            return True

    def start(self, service, version):
        if self.active(service):
            raise RuntimeError(f"{service} supervisor still running")
        atomic(self.intent_path(service), {"version": version, "running": True,
                                           "config_digest": self.config_digest})
        # Double fork: a supervisor outlives the SSH/control process and
        # does not leave an unreaped direct child in long-lived controllers.
        pid = os.fork()
        if pid == 0:
            try:
                os.setsid()
                if os.fork():
                    os._exit(0)
                with open(os.devnull, "rb") as stdin, (
                    self.root / "logs" / f"{service}.supervisor.log"
                ).open("ab") as log:
                    os.dup2(stdin.fileno(), 0)
                    os.dup2(log.fileno(), 1)
                    os.dup2(log.fileno(), 2)
                    os.execv(sys.executable, [sys.executable,
                        str(Path(__file__).with_name("supervise.py")), str(self.root), service])
            finally:
                os._exit(1)
        _, status = os.waitpid(pid, 0)
        if os.waitstatus_to_exitcode(status):
            raise RuntimeError(f"Unable to detach {service} supervisor")

    def stop(self, services=SERVICES):
        for service in services:
            atomic(self.intent_path(service), {"running": False})
        deadline = time.monotonic() + 70
        while any(self.active(s) for s in services):
            if time.monotonic() >= deadline:
                raise RuntimeError("Service did not stop; refusing to touch database")
            time.sleep(0.2)
        # A supervisor that was killed externally must not leave a writer behind.
        for service in services:
            child_path = self.root / "run" / f"{service}.child.json"
            if child_path.exists():
                try:
                    os.killpg(read(child_path)["pgid"], 0)
                except ProcessLookupError:
                    child_path.unlink()
                else:
                    raise RuntimeError(f"{service} orphan process group; inspect before recovery")
            if service == "storage" and (self.data[service] / "storage.lock").exists():
                try:
                    with lock(self.data[service] / "storage.lock"):
                        pass
                except BlockingIOError:
                    raise RuntimeError("Storage directory is owned by an unmanaged process") from None
            if self.probe(service) or self.port_open(service):
                raise RuntimeError(f"{service} port is still occupied; stop the orphan manually")

    def port_open(self, service):
        import socket
        try:
            with socket.create_connection(("127.0.0.1", self.config["internal_ports"][service]), 0.3):
                return True
        except OSError:
            return False

    def probe(self, service):
        connection = http.client.HTTPConnection(
            "127.0.0.1", self.config["internal_ports"][service], timeout=1
        )
        try:
            connection.request("GET", "/health/ready")
            response = connection.getresponse()
            body = response.read(4096)
            # Old Storage binaries have no health route. The real HTTP listener
            # must reply 404, after credential validation and SQLite open.
            return (response.status == 200 and json.loads(body).get("status") == "ok"
                    if service == "server" else response.status == 404 or response.status == 200)
        except (OSError, ValueError, http.client.HTTPException):
            return False
        finally:
            connection.close()

    def wait_ready(self, services):
        deadline = time.monotonic() + self.timeout
        stable = 0
        while time.monotonic() < deadline:
            if all(self.active(s) and self.probe(s) and
                   (self.root / "run" / f"{s}.listening").exists() for s in services):
                stable += 1
                if stable >= 3:
                    return
            else:
                stable = 0
            time.sleep(0.5)
        raise RuntimeError("Readiness timeout; inspect deploy logs")
