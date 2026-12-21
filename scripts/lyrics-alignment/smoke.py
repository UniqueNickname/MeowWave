"""Exercise the packaged engine protocol with locally synthesized audio.

Requires FFmpeg with flite/rubberband and an explicitly provisioned
PocketSphinx 5.0.4 Python environment. No network or fixture downloads.
"""
import argparse
import array
import json
import math
import subprocess
import tempfile
import wave
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "apps/client/src-tauri/src/lyrics/alignment/engine.py"
RATE = 16000
LINES = ("The yellow bird is flying high", "The green leaves fall softly down")


def worker(python, request):
    result = subprocess.run(
        [str(python), "-I", "-B", "-c", SCRIPT.read_text(encoding="utf-8")],
        input=json.dumps(request).encode("utf-8"),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=120,
        check=True,
    )
    return json.loads(result.stdout)


def samples(text, preset=None):
    cmd = ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", f"flite=text={text}:voice=slt"]
    if preset is not None:
        tempo, shift = preset
        cmd += ["-af", f"rubberband=tempo={tempo}:pitch={shift}"]
    raw = subprocess.check_output(cmd + ["-ar", str(RATE), "-ac", "1", "-f", "s16le", "pipe:1"], timeout=30)
    pcm = array.array("h")
    pcm.frombytes(raw)
    return pcm


def fixture(path, mixed):
    pcm = array.array("h", [0] * (RATE // 4))
    starts = []
    for index, line in enumerate(LINES):
        starts.append(len(pcm) * 1000 // RATE)
        if mixed == "light":
            # Modest pitch contours and longer notes while preserving flowing
            # phrase transitions; original audible backing is mixed below.
            pcm.extend(samples(line + ".", [(0.92, 1.045), (0.87, 1.080)][index]))
        elif mixed:
            # Deliberately out-of-domain challenge: individually shifted/drawn-out
            # voice units over an original backing. It is not a singing dataset.
            melody = [1.0, 1.12, 1.25, 1.49, 1.25, 1.12]
            for note, word in enumerate(line.split()):
                pcm.extend(samples(word, (0.84, melody[(note + index) % len(melody)])))
                pcm.extend([0] * (RATE // 25))
        else:
            pcm.extend(samples(line + "."))
        pcm.extend([0] * (RATE // 3))
    if mixed:
        for i in range(len(pcm)):
            time = i / RATE
            beat = math.exp(-9 * (time % 0.44))
            frequencies = ((110, 164.81, 220), (130.81, 196, 261.63)) if mixed == "light" else ((110, 164.81, 220),)
            chord = sum(math.sin(2 * math.pi * frequency * time) for frequency in frequencies[int(time / 1.76) % len(frequencies)])
            backing = (0.23 + 0.77 * beat) * 900 if mixed == "light" else 1000 * beat
            pcm[i] = min(32767, max(-32768, round(pcm[i] * 0.84 + backing * chord)))
    with wave.open(str(path), "wb") as stream:
        stream.setparams((1, 2, RATE, 0, "NONE", ""))
        stream.writeframes(pcm.tobytes())
    return starts


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--python", required=True, type=Path)
    args = parser.parse_args()
    python = args.python.absolute()
    probe = worker(python, {"probe": True})
    if not probe.get("ok"):
        raise SystemExit(f"pinned model unavailable: {probe}")
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "synthetic.wav"
        starts = fixture(path, False)
        result = worker(python, {"audio_path": str(path), "lines": LINES})
        assert result.get("ok"), result
        intervals = [(line["start_ms"], line["end_ms"]) for line in result["lines"]]
        assert len(intervals) == len(starts)
        assert all(0 <= actual - authored < 800 for actual, authored in zip((x[0] for x in intervals), starts))
        assert sum(len(line["words"]) for line in result["lines"]) == 12
        print("clean voiced:", json.dumps({"starts_ms": starts, "intervals_ms": intervals, "coverage": result["coverage"], "confidence": result["confidence"]}))
        wrong = worker(python, {"audio_path": str(path), "lines": ["A bright moon rises over silent blue water", "Time travels fast when all the lights are out"]})
        assert wrong.get("code") == "LOW_CONFIDENCE", wrong
        print("wrong transcript:", wrong["code"])
        mixed_starts = fixture(path, True)
        mixed = worker(python, {"audio_path": str(path), "lines": LINES})
        assert mixed.get("ok") or mixed.get("code") == "LOW_CONFIDENCE", mixed
        summary = {key: mixed[key] for key in ("ok", "code", "coverage", "confidence") if key in mixed}
        if mixed.get("ok"):
            summary["starts_ms"] = mixed_starts
            summary["intervals_ms"] = [(line["start_ms"], line["end_ms"]) for line in mixed["lines"]]
        print("pitched synthetic vocal + accompaniment:", json.dumps(summary))


if __name__ == "__main__":
    main()
