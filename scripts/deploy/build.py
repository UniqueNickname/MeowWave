"""Snapshot a local Git checkout without switching branches; build cached ARM64 releases."""
import datetime
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from common import SERVICES, TARGET, atomic, digest, lock, new_id, verify_release

INPUTS = ("Cargo.toml", "Cargo.lock", "apps/server", "apps/storage",
          "packages/native-music", "docs/openapi.yaml")


def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args])


def allowed(path):
    # Only build inputs, never ignored/local runtime secrets or generated files.
    return (any(path == item or path.startswith(item + "/") for item in INPUTS)
            and not any(part.startswith(".env") or part == "target"
                        or part == "__pycache__" for part in Path(path).parts))


def snapshot(repo, source, branch):
    if branch:
        if branch == "main":
            ref = "refs/remotes/origin/main"
            git(repo, "fetch", "--no-tags", "origin", "+refs/heads/main:" + ref)
        else:
            ref = "refs/heads/" + branch
        commit = git(repo, "rev-parse", "--verify", ref + "^{commit}").decode().strip()
        tree = git(repo, "ls-tree", "-r", "-z", commit, "--", *INPUTS)
        entries = [item.split(b"\t", 1) for item in tree.split(b"\0") if item]
        if any(not entry[0].startswith((b"100644 ", b"100755 ")) for entry in entries):
            raise ValueError("Selected branch contains nonregular build inputs")
        paths = b"\0".join(entry[1] for entry in entries)
        dirty = False
    else:
        commit = git(repo, "rev-parse", "HEAD").decode().strip()
        branch = git(repo, "rev-parse", "--abbrev-ref", "HEAD").decode().strip()
        dirty = bool(git(repo, "status", "--porcelain", "--untracked-files=normal"))
        paths = git(repo, "ls-files", "-c", "-o", "--exclude-standard", "-z", "--", *INPUTS)
        ref = None
    entries = set()
    for path in sorted(set(os.fsdecode(p) for p in paths.split(b"\0") if p)):
        if not allowed(path):
            continue
        dest = source / path
        if ref:
            content = git(repo, "show", f"{commit}:{path}")
        else:
            local = repo / path
            if not local.exists() and not local.is_symlink():
                continue
            if local.is_symlink() or not local.is_file():
                raise ValueError(f"Unsupported build input: {path}")
            content = local.read_bytes()
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not dest.exists() or dest.read_bytes() != content:
            dest.write_bytes(content)
        entries.add(path)
    for path in source.rglob("*"):
        if path.is_file() and path.relative_to(source).as_posix() not in entries:
            path.unlink()
    if not ref:
        # Detect a concurrent edit to the copied inputs rather than mixing revisions.
        for path in entries:
            if digest(repo / path) != digest(source / path):
                raise RuntimeError("Working tree changed during snapshot; retry build")
        again = {os.fsdecode(p) for p in git(repo, "ls-files", "-c", "-o",
                  "--exclude-standard", "-z", "--", *INPUTS).split(b"\0")
                 if p and allowed(os.fsdecode(p)) and (repo / os.fsdecode(p)).is_file()}
        if again != entries:
            raise RuntimeError("Build file set changed during snapshot; retry build")
        if commit != git(repo, "rev-parse", "HEAD").decode().strip():
            raise RuntimeError("HEAD changed during snapshot; retry build")
    return {"branch": branch, "commit": commit, "dirty": dirty}


def fingerprint(source, files):
    sha = hashlib.sha256()
    for path in sorted(files):
        if path.is_file():
            sha.update(path.relative_to(source).as_posix().encode() + b"\0")
            sha.update(bytes.fromhex(digest(path)))
    return sha.hexdigest()


def build(repo, cache, selected, branch=None):
    cache.mkdir(parents=True, exist_ok=True)
    with lock(cache / "build.lock"):
        source = cache / "source"
        source.mkdir(exist_ok=True)
        meta = snapshot(repo, source, branch)
        meta["source_sha256"] = fingerprint(source, source.rglob("*"))
        env = os.environ.copy()
        env["MEOWWAVE_DEPLOY_CACHE"] = str(cache)
        args = []
        for s in selected:
            args += ["-p", f"meowwave-{s}", "--bin", f"meowwave-{s}"]
        subprocess.run(["bash", str(Path(__file__).with_name("build-arm64.sh")), *args],
                       cwd=source, env=env, check=True)
        ident = new_id()
        parent = cache / "packages"
        parent.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=parent) as temporary:
            stage = Path(temporary) / ident
            stage.mkdir()
            # This conservative fingerprint forbids mixed API contracts.
            protocol = fingerprint(source, [source / "docs/openapi.yaml"])
            services = {}
            for s in selected:
                name = f"meowwave-{s}"
                binary = cache / "target" / TARGET / "release" / name
                target = stage / name
                shutil.copyfile(binary, target)
                if s == "server":
                    schema = fingerprint(source, (source / "apps/server/migrations").glob("*.sql"))
                else:
                    # Storage schema is embedded in Rust. Conservative on
                    # rollback: any change in these schema-owning modules requires review.
                    schema = fingerprint(source, [source / "apps/storage/src/lib.rs",
                                                   source / "apps/storage/src/online_cache.rs",
                                                   source / "apps/storage/src/layout/repair.rs"])
                services[s] = {"size": target.stat().st_size, "sha256": digest(target),
                               "schema": schema, "preflight":
                                   '"deploy-check"' in (source / f"apps/{s}/src/main.rs").read_text()}
            manifest = {**meta, "format": 1, "id": ident, "target": TARGET,
                        "built_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                        "protocol": protocol, "services": services}
            atomic(stage / "manifest.json", manifest)
            verify_release(stage)
            result = parent / ident
            os.replace(stage, result)
        print(f"Package: {result}", flush=True)
        return result
