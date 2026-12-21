"""Offline CPU smoke for an explicitly installed multilingual Whisper model."""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path

from smoke import LINES, fixture, worker

PHRASES = {
    "ru": ("Сегодня очень хорошая погода", "Я люблю слушать музыку"),
    "ja": ("今日はいい天気です", "音楽を聞くのが好きです"),
}


def describe(result):
    values = {key: result[key] for key in ("ok", "code", "coverage", "confidence") if key in result}
    if result.get("ok"):
        values["intervals_ms"] = [(row["start_ms"], row["end_ms"]) for row in result["lines"]]
        values["authored_groups"] = sum(len(row["words"]) for row in result["lines"])
    return json.dumps(values)


def espeak_fixture(args, lang, text, output):
    speech = output.parent / "speech.wav"
    command = [str(args.espeak.absolute())]
    if args.espeak_data:
        command.append(f"--path={args.espeak_data.absolute()}")
    # eSpeak's Japanese voice reads many Kanji as literal character names.
    # Give it phonetic kana for the same authored utterance.
    pronunciation = ("きょうはいいてんきです", "おんがくをきくのがすきです") if lang == "ja" else text
    command.extend(["-v", lang, "-s", "140", "-w", str(speech), "。".join(pronunciation) if lang == "ja" else ". ".join(pronunciation)])
    subprocess.run(command, check=True, timeout=30)
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", str(speech), "-ar", "16000", "-ac", "1", str(output)],
        check=True, timeout=30,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--python", required=True, type=Path)
    parser.add_argument("--model", required=True, type=Path)
    parser.add_argument("--espeak", type=Path)
    parser.add_argument("--espeak-data", type=Path)
    args = parser.parse_args()
    python = args.python.absolute()
    model = str(args.model.absolute())
    probe = worker(python, {"probe": True, "model_path": model})
    assert probe.get("ok"), probe
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "synthetic.wav"

        def run(lines):
            return worker(python, {"audio_path": str(path), "lines": lines, "model_path": model})

        fixture(path, False)
        clean = run(LINES)
        assert clean.get("ok"), clean
        print("spoken en:", describe(clean))
        wrong = run(["A bright moon rises over silent blue water", "Time travels fast when all the lights are out"])
        assert wrong.get("code") == "LOW_CONFIDENCE", wrong
        print("wrong transcript:", describe(wrong))
        fixture(path, True)
        mixed = run(LINES)
        assert mixed.get("ok") or mixed.get("code") == "LOW_CONFIDENCE", mixed
        print("strongly pitched synthetic vocal + accompaniment:", describe(mixed))
        fixture(path, "light")
        mild = run(LINES)
        assert mild.get("ok") or mild.get("code") == "LOW_CONFIDENCE", mild
        print("lightly pitched/held synthetic vocal + accompaniment:", describe(mild))
        if args.espeak:
            for lang, text in PHRASES.items():
                espeak_fixture(args, lang, text, path)
                result = run(text)
                assert result.get("ok") or result.get("code") == "LOW_CONFIDENCE", result
                print(f"spoken {lang}:", describe(result))


if __name__ == "__main__":
    main()
