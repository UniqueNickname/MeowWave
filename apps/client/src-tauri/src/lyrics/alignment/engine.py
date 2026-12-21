"""MeowWave's isolated PocketSphinx worker. One bounded JSON request on stdin."""

import bisect
import json
import math
import os
import re
import struct
import sys
import unicodedata
import wave
from collections import Counter
from difflib import SequenceMatcher
from importlib.metadata import version
from pathlib import Path

MODEL_VERSION = "5.0.4"
ENGINE = f"pocketsphinx-{MODEL_VERSION}-en-us"
WHISPER_VERSION = "1.2.1"
WHISPER_ENGINE = f"faster-whisper-{WHISPER_VERSION}-local-multilingual-int8"
MODEL_LIMITS = {
    "config.json": 64 * 1024,
    "model.bin": 192 * 1024 * 1024,
    "tokenizer.json": 8 * 1024 * 1024,
    "vocabulary.txt": 4 * 1024 * 1024,
}
MAX_REQUEST_BYTES = 64 * 1024
MAX_TEXT_BYTES = 8 * 1024
MAX_LINES = 180
MAX_WORDS = 1500
MAX_RECOGNIZED_WORDS = 3600
SAMPLE_RATE = 16000
MAX_FRAMES = SAMPLE_RATE * 480
ANCHOR_WINDOW_MS = 650
MIN_COVERAGE = 0.65
MIN_CONFIDENCE = 0.60
MIN_LINE_COVERAGE = 0.45
WORD = re.compile(r"[A-Za-z]+(?:['’][A-Za-z]+)*")
DICT_VARIANT = re.compile(r"\([0-9]+\)$")


class Rejected(Exception):
    def __init__(self, code, **metrics):
        super().__init__(code)
        self.metrics = metrics


def decoder_class():
    try:
        if version("pocketsphinx") != MODEL_VERSION:
            raise Rejected("MODEL_UNAVAILABLE")
        from pocketsphinx import Decoder, get_model_path

        model = Path(get_model_path()) / "en-us"
        if not (
            (model / "en-us").is_dir()
            and (model / "cmudict-en-us.dict").is_file()
            and (model / "en-us.lm.bin").is_file()
        ):
            raise Rejected("MODEL_UNAVAILABLE")
        return Decoder, model
    except (ImportError, OSError, ValueError) as error:
        raise Rejected("MODEL_UNAVAILABLE") from error


def read_transcript(lines):
    if not isinstance(lines, list) or not 1 <= len(lines) <= MAX_LINES:
        raise Rejected("INVALID_INPUT")
    result = []
    size = count = 0
    for index, line in enumerate(lines):
        if not isinstance(line, str):
            raise Rejected("INVALID_INPUT")
        size += len(line.encode("utf-8"))
        if size > MAX_TEXT_BYTES:
            raise Rejected("INVALID_INPUT")
        if not line.strip():
            continue
        # No guessed pronunciation or transliteration for non-English words.
        if any(char.isalnum() and not (char.isascii() and char.isalpha()) for char in line):
            raise Rejected("UNSUPPORTED_TEXT")
        matches = list(WORD.finditer(line))
        count += len(matches)
        if not matches:
            raise Rejected("UNSUPPORTED_TEXT")
        if count > MAX_WORDS:
            raise Rejected("INVALID_INPUT")
        words = []
        # Python indices count code points; the player slices UTF-16 strings.
        offsets = [0]
        for char in line:
            offsets.append(offsets[-1] + (2 if ord(char) >= 0x10000 else 1))
        for match in matches:
            spoken = match.group().lower().replace("’", "'")
            words.append((spoken, offsets[match.start()], offsets[match.end()]))
        result.append((index, words))
    if not count:
        raise Rejected("UNSUPPORTED_TEXT")
    return result


def read_audio(path):
    if not isinstance(path, str) or len(path) > 8192 or not Path(path).is_absolute():
        raise Rejected("INVALID_INPUT")
    try:
        with wave.open(path, "rb") as stream:
            frames = stream.getnframes()
            if (
                stream.getnchannels() != 1
                or stream.getsampwidth() != 2
                or stream.getframerate() != SAMPLE_RATE
                or not 1 <= frames <= MAX_FRAMES
            ):
                raise Rejected("UNSUPPORTED_AUDIO")
            pcm = stream.readframes(frames)
            if len(pcm) != frames * 2:
                raise Rejected("UNSUPPORTED_AUDIO")
            return pcm, frames * 1000 // SAMPLE_RATE
    except (EOFError, OSError, ValueError, wave.Error) as error:
        raise Rejected("UNSUPPORTED_AUDIO") from error


def decode(decoder, pcm, duration):
    decoder.start_utt()
    decoder.process_raw(pcm, full_utt=True)
    decoder.end_utt()
    segments = []
    for segment in decoder.seg() or ():
        word = DICT_VARIANT.sub("", segment.word.lower())
        if not WORD.fullmatch(word):
            continue
        start = segment.start_frame * 10  # PocketSphinx configured to 100 frames/s.
        end = min(duration, (segment.end_frame + 1) * 10)
        if 0 <= start < end:
            segments.append((word, start, end))
        if len(segments) > MAX_RECOGNIZED_WORDS:
            raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    return segments


def independent_support(forced, recognized):
    centers = [(start + end) // 2 for _, start, end in recognized]
    pointer = 0
    support = []
    for word, start, end in forced:
        center = (start + end) // 2
        lo = bisect.bisect_left(centers, center - ANCHOR_WINDOW_MS, lo=pointer)
        hi = bisect.bisect_right(centers, center + ANCHOR_WINDOW_MS, lo=lo)
        options = [i for i in range(lo, hi) if recognized[i][0] == word]
        nearest = min(options, key=lambda i: abs(centers[i] - center), default=None)
        if nearest is None:
            support.append((0, 0.0))
        else:
            support.append((1, 1.0 - abs(centers[nearest] - center) / ANCHOR_WINDOW_MS))
            pointer = nearest + 1
    return support


def local_model_dir(value):
    if not isinstance(value, str) or len(value) > 8192 or not Path(value).is_absolute():
        raise Rejected("MODEL_UNAVAILABLE")
    directory = Path(value).resolve(strict=True)
    if not directory.is_dir():
        raise Rejected("MODEL_UNAVAILABLE")
    if os.name == "nt":
        from ctypes import windll
        # Fixed/removable local volumes only. Reject SMB/UNC and mapped shares.
        if windll.kernel32.GetDriveTypeW(str(directory.anchor)) not in (2, 3):
            raise Rejected("MODEL_UNAVAILABLE")
    limits = dict(MODEL_LIMITS)
    optional = directory / "preprocessor_config.json"
    if optional.exists() or optional.is_symlink():
        limits[optional.name] = 64 * 1024
    for name, limit in limits.items():
        path = directory / name
        # Do not let the optional tokenizer/preprocessor path trigger a hub
        # fallback or dereference inputs from a different directory.
        if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= limit:
            raise Rejected("MODEL_UNAVAILABLE")
    return directory


def whisper_model(model_path):
    try:
        directory = local_model_dir(model_path)
        if version("faster-whisper") != WHISPER_VERSION:
            raise Rejected("MODEL_UNAVAILABLE")
        # Set offline controls before the package imports huggingface_hub.
        os.environ.update({
            "HF_HUB_OFFLINE": "1",
            "HF_HUB_DISABLE_TELEMETRY": "1",
            "TRANSFORMERS_OFFLINE": "1",
            "OMP_NUM_THREADS": "1",
            "MKL_NUM_THREADS": "1",
            "OPENBLAS_NUM_THREADS": "1",
            "TOKENIZERS_PARALLELISM": "false",
            "UCX_VFS_ENABLE": "n",
        })
        from faster_whisper import WhisperModel

        model = WhisperModel(
            str(directory), device="cpu", compute_type="int8",
            cpu_threads=1, num_workers=1, local_files_only=True,
        )
        if not model.model.is_multilingual:
            raise Rejected("MODEL_UNAVAILABLE")
        return model
    except (ImportError, OSError, ValueError, RuntimeError) as error:
        raise Rejected("MODEL_UNAVAILABLE") from error


def east_asian(char):
    return (
        0x3040 <= ord(char) <= 0x30FF or 0x3400 <= ord(char) <= 0x9FFF
        or 0x20000 <= ord(char) <= 0x323AF
    )


def language_hint(text):
    # A script-only hint is safe where its presence identifies a language.
    # Shared scripts such as Latin, Cyrillic, and Han remain auto-detected.
    japanese = any(0x3040 <= ord(char) <= 0x30FF for char in text)
    korean = any(0xAC00 <= ord(char) <= 0xD7AF for char in text)
    return None if japanese == korean else "ja" if japanese else "ko"


def unicode_units(text):
    offsets = [0]
    for char in text:
        offsets.append(offsets[-1] + (2 if ord(char) >= 0x10000 else 1))
    index = 0
    while index < len(text):
        start = index
        char = text[index]
        index += 1
        if not char.isalnum():
            continue
        if not east_asian(char):
            while index < len(text) and not east_asian(text[index]):
                next_char = text[index]
                suffix = index + 1 < len(text) and text[index + 1].isalnum()
                if next_char.isalnum() or unicodedata.category(next_char).startswith("M") or (
                    next_char in "'’" and suffix
                ):
                    index += 1
                else:
                    break
        else:
            while index < len(text) and unicodedata.category(text[index]).startswith("M"):
                index += 1
        norm = unicodedata.normalize("NFKC", text[start:index]).casefold().replace("’", "'").replace("ё", "е")
        yield norm, offsets[start], offsets[index]


def whisper_transcript(lines):
    if not isinstance(lines, list) or not 1 <= len(lines) <= MAX_LINES:
        raise Rejected("INVALID_INPUT")
    authored = []
    size = 0
    for index, line in enumerate(lines):
        if not isinstance(line, str):
            raise Rejected("INVALID_INPUT")
        size += len(line.encode("utf-8"))
        if size > MAX_TEXT_BYTES:
            raise Rejected("INVALID_INPUT")
        current = [(token, index, start, end) for token, start, end in unicode_units(line)]
        if not current and line.strip():
            raise Rejected("UNSUPPORTED_TEXT")
        authored.extend(current)
        if len(authored) > MAX_WORDS:
            raise Rejected("INVALID_INPUT")
    if not authored:
        raise Rejected("UNSUPPORTED_TEXT")
    return authored


def whisper_matches(authored, observed, groups):
    matcher = SequenceMatcher(None, [row[0] for row in authored], observed, autojunk=False)
    aligned = {
        match.b + i: match.a + i
        for match in matcher.get_matching_blocks() for i in range(match.size)
    }
    timed = {}
    earned = Counter()
    score = 0.0
    previous_end = 0
    for start_index, stop_index, start_ms, end_ms, probability in groups:
        positions = [aligned.get(i) for i in range(start_index, stop_index)]
        initial = positions[0]
        if initial is None or any(pos != initial + i for i, pos in enumerate(positions)):
            continue
        first, last = authored[initial], authored[initial + len(positions) - 1]
        if first[1] != last[1] or start_ms < previous_end:
            continue
        row = timed.setdefault(first[1], [])
        row.append({"from": first[2], "to": last[3], "start_ms": start_ms, "end_ms": end_ms})
        previous_end = end_ms
        earned[first[1]] += len(positions)
        score += len(positions) * probability
    return timed, earned, score


def align_whisper(request):
    authored = whisper_transcript(request["lines"])
    pcm, duration = read_audio(request["audio_path"])
    model = whisper_model(request["model_path"])
    import numpy as np

    samples = np.frombuffer(pcm, dtype="<i2").astype(np.float32) / 32768
    if np.mean(np.square(samples[::32])) < (120 / 32768) ** 2:
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    segments, _ = model.transcribe(
        samples, language=language_hint(" ".join(request["lines"])),
        task="transcribe", beam_size=1, best_of=1, temperature=0.0,
        condition_on_previous_text=False, word_timestamps=True,
        no_speech_threshold=0.6, log_prob_threshold=-1.0,
        compression_ratio_threshold=2.4, hallucination_silence_threshold=1.0,
    )
    observed = []
    groups = []
    for segment in segments:
        for word in segment.words or ():
            tokens = [token for token, _, _ in unicode_units(word.word)]
            if not tokens or not all(math.isfinite(v) for v in (word.start, word.end, word.probability)):
                continue
            start, end = round(word.start * 1000), round(word.end * 1000)
            if not (0 <= start < min(duration, end) and end <= duration + 20 and end - start <= 3500 and 0.55 <= word.probability <= 1.0):
                continue
            right = len(observed) + len(tokens)
            if right > MAX_RECOGNIZED_WORDS:
                raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
            groups.append((len(observed), right, start, min(duration, end), word.probability))
            observed.extend(tokens)
    rows, matched, score = whisper_matches(authored, observed, groups)
    coverage, confidence = sum(matched.values()) / len(authored), score / len(authored)
    metrics = {"coverage": round(coverage, 4), "confidence": round(confidence, 4)}
    if coverage < MIN_COVERAGE or confidence < MIN_CONFIDENCE:
        raise Rejected("LOW_CONFIDENCE", **metrics)
    bounds = {}
    for _, index, start, end in authored:
        if index in bounds:
            bounds[index][1] = end
        else:
            bounds[index] = [start, end]
    # A partially supported line may retain gaps, but never use an interior
    # anchor as if it were the actual authored start/end of a line.
    counts = Counter(row[1] for row in authored)
    if any(not rows.get(index) or rows[index][0]["from"] != bounds[index][0]
           or rows[index][-1]["to"] != bounds[index][1]
           or matched[index] / counts[index] < MIN_LINE_COVERAGE for index in bounds):
        raise Rejected("LOW_CONFIDENCE", **metrics)
    result = [
        {"index": index, "start_ms": words[0]["start_ms"], "end_ms": words[-1]["end_ms"], "words": words}
        for index, words in rows.items()
    ]
    return {"ok": True, "engine": WHISPER_ENGINE, **metrics, "lines": result}


def align(request):
    if set(request) != {"audio_path", "lines"}:
        raise Rejected("INVALID_INPUT")
    transcript = read_transcript(request["lines"])
    pcm, duration = read_audio(request["audio_path"])
    # Reject silence before allocating decoder state. Sample at approx. 500 Hz.
    samples = [struct.unpack_from("<h", pcm, offset)[0] for offset in range(0, len(pcm), 64)]
    if sum(value * value for value in samples) < len(samples) * 120**2:
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    Decoder, model = decoder_class()
    kwargs = {
        "hmm": str(model / "en-us"),
        "dict": str(model / "cmudict-en-us.dict"),
        "lm": str(model / "en-us.lm.bin"),
        "frate": 100,
        "samprate": SAMPLE_RATE,
        "loglevel": "ERROR",
    }
    try:
        decoder = Decoder(**kwargs)
    except (RuntimeError, OSError, ValueError) as error:
        raise Rejected("MODEL_UNAVAILABLE") from error
    spoken = [word for _, line in transcript for word, _, _ in line]
    if any(not decoder.lookup_word(word) for word in set(spoken)):
        raise Rejected("UNSUPPORTED_TEXT")
    # Recognize without seeing the submitted text first. The constrained pass
    # alone can return seemingly precise timings for a wrong transcript.
    recognized = decode(decoder, pcm, duration)
    lexical_upper_bound = sum((Counter(spoken) & Counter(word for word, _, _ in recognized)).values())
    if lexical_upper_bound < len(spoken) * MIN_COVERAGE:
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    try:
        decoder.set_align_text(" ".join(spoken))
        forced = decode(decoder, pcm, duration)
    except RuntimeError as error:
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0) from error
    if [word for word, _, _ in forced] != spoken:
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    if any(end - start > 3500 for _, start, end in forced) or any(
        right[1] < left[2] for left, right in zip(forced, forced[1:])
    ):
        raise Rejected("LOW_CONFIDENCE", coverage=0.0, confidence=0.0)
    support = independent_support(forced, recognized)
    coverage = sum(evidence for evidence, _ in support) / len(support)
    confidence = sum(0.75 * evidence + 0.25 * closeness for evidence, closeness in support) / len(support)
    metrics = {"coverage": round(coverage, 4), "confidence": round(confidence, 4)}
    if coverage < MIN_COVERAGE or confidence < MIN_CONFIDENCE:
        raise Rejected("LOW_CONFIDENCE", **metrics)
    result = []
    cursor = 0
    for index, line in transcript:
        stop = cursor + len(line)
        if sum(evidence for evidence, _ in support[cursor:stop]) / len(line) < MIN_LINE_COVERAGE:
            raise Rejected("LOW_CONFIDENCE", **metrics)
        words = []
        for (_, start, end), (_, left, right) in zip(forced[cursor:stop], line):
            words.append({"from": left, "to": right, "start_ms": start, "end_ms": end})
        result.append({"index": index, "start_ms": words[0]["start_ms"], "end_ms": words[-1]["end_ms"], "words": words})
        cursor = stop
    return {"ok": True, "engine": ENGINE, **metrics, "lines": result}


def main():
    # Save the protocol descriptor before importing native libraries. Their
    # C-level diagnostics must not corrupt stdout or expose private inputs.
    wire = os.dup(sys.stdout.fileno())
    with open(os.devnull, "wb") as sink:
        os.dup2(sink.fileno(), sys.stdout.fileno())
        os.dup2(sink.fileno(), sys.stderr.fileno())
    try:
        raw = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
        if len(raw) > MAX_REQUEST_BYTES:
            raise Rejected("INVALID_INPUT")
        request = json.loads(raw)
        if not isinstance(request, dict):
            raise Rejected("INVALID_INPUT")
        if request.get("probe") is True and set(request) <= {"probe", "model_path"}:
            if "model_path" in request:
                whisper_model(request["model_path"])
                response = {"ok": True, "engine": WHISPER_ENGINE}
            else:
                decoder_class()
                response = {"ok": True, "engine": ENGINE}
        elif set(request) == {"audio_path", "lines", "model_path"}:
            response = align_whisper(request)
        else:
            response = align(request)
    except Rejected as error:
        response = {"ok": False, "code": str(error), **error.metrics}
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        response = {"ok": False, "code": "INVALID_INPUT"}
    except Exception:  # No input/path or decoder diagnostic may cross this boundary.
        response = {"ok": False, "code": "ALIGNMENT_FAILED"}
    with os.fdopen(wire, "wb") as stream:
        stream.write(json.dumps(response, separators=(",", ":")).encode("utf-8") + b"\n")


if __name__ == "__main__":
    main()
