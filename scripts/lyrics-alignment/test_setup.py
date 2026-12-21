"""Checks for setup's local configuration changes without downloading packages."""

from pathlib import Path, PureWindowsPath
from tempfile import TemporaryDirectory
import unittest

from setup import PYTHON_KEY, enable_in_dotenv


class LyricsSetupTests(unittest.TestCase):
    def test_new_configuration_is_created_once(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / ".env"
            python = Path("C:/MeowWave/lyrics-venv/Scripts/python.exe")
            self.assertTrue(enable_in_dotenv(path, python))
            expected = f'{PYTHON_KEY}="{python.as_posix()}"\n'.encode("utf-8")
            self.assertEqual(path.read_bytes(), expected)
            self.assertFalse(enable_in_dotenv(path, Path("other/python.exe")))
            self.assertEqual(path.read_bytes(), expected)

    def test_empty_placeholder_is_filled_without_rewriting_settings(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / ".env"
            before = f"\ufeffMEOWWAVE_BIND=127.0.0.1:8787\r\n{PYTHON_KEY}=".encode("utf-8")
            path.write_bytes(before)
            python = Path("C:/Users/Test User/venv/python.exe")
            self.assertTrue(enable_in_dotenv(path, python))
            self.assertEqual(path.read_bytes(), before + f'\r\n{PYTHON_KEY}="{python.as_posix()}"\r\n'.encode("utf-8"))

    def test_repairs_legacy_generated_windows_path_only(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / ".env"
            python = PureWindowsPath("C:/Users/Test User/AppData/Local/MeowWave/lyrics-venv/Scripts/python.exe")
            original = "\ufeffMEOWWAVE_BIND=127.0.0.1:8787\r\n"
            after = "\r\nUNRELATED=kept\r\n"
            path.write_bytes(f"{original}{PYTHON_KEY}={python}{after}".encode("utf-8"))
            self.assertTrue(enable_in_dotenv(path, python))
            expected = f'{original}{PYTHON_KEY}="{python.as_posix()}"{after}'.encode("utf-8")
            self.assertEqual(path.read_bytes(), expected)
            self.assertFalse(enable_in_dotenv(path, python))
            custom = f"{PYTHON_KEY}=D:/Custom/python.exe\n".encode("utf-8")
            path.write_bytes(custom)
            self.assertFalse(enable_in_dotenv(path, python))
            self.assertEqual(path.read_bytes(), custom)


if __name__ == "__main__":
    unittest.main()
