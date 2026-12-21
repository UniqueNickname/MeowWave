"""Model-independent regressions for the bundled offline worker."""
import importlib.util
import math
import struct
import tempfile
import unittest
import wave
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "apps/client/src-tauri/src/lyrics/alignment/engine.py"
spec = importlib.util.spec_from_file_location("lyrics_align", SCRIPT)
engine = importlib.util.module_from_spec(spec)
spec.loader.exec_module(engine)


class EngineTest(unittest.TestCase):
    def test_offsets_preserve_raw_utf16_and_line_identity(self):
        self.assertEqual(
            engine.read_transcript(["", "🍀  Don't go!"]),
            [(1, [("don't", 4, 9), ("go", 10, 12)])],
        )
        self.assertEqual(engine.read_transcript(["can’t stop"])[0][1][0], ("can't", 0, 5))

    def test_unsupported_or_oversized_text(self):
        for lines, code in [
            (["кириллица"], "UNSUPPORTED_TEXT"),
            (["光"], "UNSUPPORTED_TEXT"),
            (["two 2"], "UNSUPPORTED_TEXT"),
            ([""], "UNSUPPORTED_TEXT"),
            (["x"] * 181, "INVALID_INPUT"),
            (["go " * 1501], "INVALID_INPUT"),
            (["a" * 8193], "INVALID_INPUT"),
        ]:
            with self.subTest(code=code), self.assertRaisesRegex(engine.Rejected, code):
                engine.read_transcript(lines)

    def test_confidence_does_not_count_same_word_in_wrong_place_or_twice(self):
        forced = [("go", 100, 150), ("go", 170, 220), ("through", 2000, 2200)]
        recognized = [("go", 120, 150), ("through", 3500, 3750)]
        support = engine.independent_support(forced, recognized)
        self.assertEqual([item[0] for item in support], [1, 0, 0])
        self.assertAlmostEqual(support[0][1], 1 - 10 / 650)

    def test_unicode_groups_use_exact_offsets_without_splitting_asr_cues(self):
        authored = engine.whisper_transcript(["🍀 Привет, мир!", "かな世界"])
        tokens = [row[0] for row in authored]
        groups = [(0, 1, 100, 200, 0.9), (1, 2, 400, 500, 0.9),
                  (2, 4, 600, 800, 0.9), (4, 6, 850, 1000, 0.9)]
        rows, earned, score = engine.whisper_matches(authored, tokens, groups)
        self.assertEqual(rows[0][0], {"from": 3, "to": 9, "start_ms": 100, "end_ms": 200})
        self.assertEqual(rows[1][0], {"from": 0, "to": 2, "start_ms": 600, "end_ms": 800})
        self.assertEqual(earned, {0: 2, 1: 4})
        self.assertAlmostEqual(score, 5.4)
        self.assertEqual(engine.language_hint("こんにちは世界"), "ja")
        self.assertIsNone(engine.language_hint("Привет мир 世界"))
        self.assertEqual([unit[0] for unit in engine.unicode_units("Зелёный")], ["зеленый"])

    def test_whisper_does_not_invent_words_or_combine_cross_line_spans(self):
        authored = engine.whisper_transcript(["hello wild world", "новый день"])
        tokens = ["hello", "world", "новый", "день"]
        groups = [(0, 1, 0, 100, 0.8), (1, 3, 150, 320, 0.9), (3, 4, 350, 440, 0.9)]
        rows, earned, _ = engine.whisper_matches(authored, tokens, groups)
        self.assertEqual(earned, {0: 1, 1: 1})
        self.assertEqual(rows[0], [{"from": 0, "to": 5, "start_ms": 0, "end_ms": 100}])
        self.assertEqual(rows[1], [{"from": 6, "to": 10, "start_ms": 350, "end_ms": 440}])

    def test_model_dir_requires_complete_local_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with self.assertRaisesRegex(engine.Rejected, "MODEL_UNAVAILABLE"):
                engine.local_model_dir("Systran/faster-whisper-tiny")
            for file in ("model.bin", "config.json", "vocabulary.txt"):
                (root / file).write_bytes(b"model fixture")
            with self.assertRaisesRegex(engine.Rejected, "MODEL_UNAVAILABLE"):
                engine.local_model_dir(str(root))
            (root / "tokenizer.json").write_bytes(b"tokenizer fixture")
            self.assertEqual(engine.local_model_dir(str(root)), root.resolve())

    def test_wave_bounds_and_silence_rejection(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "synthetic.wav"
            with wave.open(str(path), "wb") as stream:
                stream.setparams((1, 2, 16000, 0, "NONE", ""))
                stream.writeframes(b"\0\0" * 1600)
            self.assertEqual(engine.read_audio(str(path))[1], 100)
            with self.assertRaisesRegex(engine.Rejected, "LOW_CONFIDENCE"):
                engine.align({"audio_path": str(path), "lines": ["hello world"]})
            with wave.open(str(path), "wb") as stream:
                stream.setparams((1, 2, 48000, 0, "NONE", ""))
                stream.writeframes(struct.pack("<hh", 1700, round(math.sin(1) * 1700)))
            with self.assertRaisesRegex(engine.Rejected, "UNSUPPORTED_AUDIO"):
                engine.read_audio(str(path))


if __name__ == "__main__":
    unittest.main()
