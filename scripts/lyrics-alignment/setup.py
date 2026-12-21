"""Install the pinned Windows PocketSphinx environment for the local client."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import venv

PYTHON_KEY = "MEOWWAVE_LYRICS_ALIGNMENT_PYTHON"
MODEL_KEY = "MEOWWAVE_LYRICS_ALIGNMENT_MODEL"
PACKAGE = "pocketsphinx==5.0.4"


def enable_in_dotenv(path, python):
    """Fill a missing setting, leaving all existing bytes and choices alone."""
    before = path.read_bytes() if path.exists() else b""
    vals = before.decode("utf-8-sig").splitlines()
    if any(line.startswith(PYTHON_KEY + "=") and line.split("=", 1)[1].strip() for line in vals):
        return False
    if any(char in str(python) for char in "\r\n"):
        raise ValueError("The Python path must fit on one line in .env.")
    newline = b"\r\n" if b"\r\n" in before else b"\n"
    separator = newline if before and not before.endswith((b"\r", b"\n")) else b""
    with path.open("ab") as output:
        output.write(separator + f"{PYTHON_KEY}={python}".encode("utf-8") + newline)
    return True


def main():
    if os.name != "nt" or sys.version_info[:2] != (3, 12) or sys.maxsize <= 2**32:
        print("Lyrics setup requires Python 3.12 x64 on Windows.", file=sys.stderr)
        return 1
    local = os.environ.get("LOCALAPPDATA")
    if not local or not Path(local).is_absolute():
        print("LOCALAPPDATA is not available.", file=sys.stderr)
        return 1
    root = Path(__file__).resolve().parents[2]
    environment = Path(local) / "MeowWave" / "lyrics-venv"
    python = environment / "Scripts" / "python.exe"
    try:
        if not python.is_file():
            venv.EnvBuilder(with_pip=True).create(environment)
        subprocess.run([str(python), "-I", "-m", "pip", "install", "--only-binary=:all:", PACKAGE], check=True)
        subprocess.run([
            str(python), "-I", "-c",
            "from importlib.metadata import version; from pocketsphinx import get_model_path; "
            "from pathlib import Path; "
            "assert version('pocketsphinx') == '5.0.4'; "
            "assert (Path(get_model_path()) / 'en-us' / 'en-us').is_dir()",
        ], check=True)
        if os.environ.get(PYTHON_KEY) and Path(os.environ[PYTHON_KEY]) != python:
            print(f"Existing {PYTHON_KEY} kept. To select the installed environment, use:")
            print(f"{PYTHON_KEY}={python}")
        elif enable_in_dotenv(root / ".env", python):
            print("Local lyrics alignment configured in .env.")
        else:
            print("Existing Python setting in .env kept.")
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        print(f"Lyrics setup failed: {exc}", file=sys.stderr)
        return 1
    if os.environ.get(MODEL_KEY):
        print(f"Existing {MODEL_KEY} kept. Unset it to use PocketSphinx instead of Whisper.")
    explicit_ffmpeg = os.environ.get("MEOWWAVE_FFMPEG_PATH")
    if not (Path(explicit_ffmpeg).is_file() if explicit_ffmpeg else shutil.which("ffmpeg.exe")):
        print("FFmpeg not found. Install it or set MEOWWAVE_FFMPEG_PATH; see README.md.")
    print(r"Restart the client with .\meowwave.cmd client.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
