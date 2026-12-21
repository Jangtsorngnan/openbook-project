import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class ReleaseTest(unittest.TestCase):
    def test_cli_reports_canonical_version_without_starting_service(self):
        app_dir = Path(__file__).resolve().parents[1]
        release_source = (app_dir / "core" / "release.py").read_text(encoding="utf-8")
        version = re.search(r'^VERSION = "([^"]+)"$', release_source, flags=re.M)[1]
        self.assertRegex(version, r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")
        with tempfile.TemporaryDirectory() as temporary:
            data = Path(temporary) / "untouched"
            completed = subprocess.run(
                [sys.executable, str(app_dir / "library.py"), "--version"],
                cwd=temporary,
                env={
                    **os.environ,
                    "OBL_DATA": str(data),
                    "OBL_BOOKS_DIR": str(Path(temporary) / "nonexistent-books"),
                },
                check=True,
                capture_output=True,
                text=True,
                timeout=15,
            )
            self.assertEqual(completed.stdout.strip(), f"OpenBook Project {version}")
            self.assertFalse(data.exists())
