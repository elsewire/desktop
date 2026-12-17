"""Filesystem tests for source integrity and local package staging."""

import tempfile
import unittest
from pathlib import Path

from package import stage
from prepare import prepare


class PreparationTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def test_bad_archive_does_not_create_destination(self):
        archive = self.root / "upstream.tar.gz"
        archive.write_bytes(b"corrupt download")
        destination = self.root / "tdesktop"
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            prepare(destination, archive)
        self.assertEqual(list(self.root.iterdir()), [archive])

    def test_never_replace_existing_source(self):
        with self.assertRaises(FileExistsError):
            prepare(self.root, self.root / "missing.tar.gz")

    def test_refuse_empty_or_mismatched_worker(self):
        gui = self.root / "Elsewire.exe"
        gui.write_bytes(b"GUI fixture")
        destination = self.root / "package"
        worker = self.root / "elsewire-worker.exe"
        worker.touch()
        with self.assertRaises(FileNotFoundError):
            stage(gui, destination, worker)
        with self.assertRaises(ValueError):
            stage(gui, destination, self.root / "elsewire-worker")
        self.assertFalse(destination.exists())

    def test_windows_optional_module_layout(self):
        gui = self.root / "Elsewire.exe"
        worker = self.root / "elsewire-worker.exe"
        module = Path("modules/x64/d3d/d3dcompiler_47.dll")
        (self.root / module.parent).mkdir(parents=True)
        gui.write_bytes(b"GUI fixture")
        worker.write_bytes(b"worker fixture")
        (self.root / module).write_bytes(b"module fixture")
        destination = self.root / "package"
        stage(gui, destination, worker)
        self.assertEqual((destination / module).read_bytes(), b"module fixture")

    def test_stage_both_layouts(self):
        for suffix in ("", ".exe"):
            with self.subTest(suffix=suffix):
                output = self.root / ("package" + suffix)
                gui = self.root / ("Elsewire" + suffix)
                worker = self.root / ("elsewire-worker" + suffix)
                gui.write_bytes(b"GUI fixture")
                gui.chmod(0o755)
                with self.assertRaises(FileNotFoundError):
                    stage(gui, output, worker)
                self.assertFalse(output.exists())
                worker.write_bytes(b"worker fixture")
                worker.chmod(0o755)
                stage(gui, output, worker)
                self.assertEqual((output / gui.name).read_bytes(), gui.read_bytes())
                self.assertEqual((output / worker.name).read_bytes(), worker.read_bytes())
                for name in ("LEGAL", "LICENSE", "LICENSE-APACHE", "NOTICE.md", "BUILDING.md"):
                    self.assertTrue((output / name).is_file())
                with self.assertRaises(FileExistsError):
                    stage(gui, output, worker)
                with self.assertRaises(ValueError):
                    stage(self.root / "Telegram", self.root / "invalid", worker)


if __name__ == "__main__":
    unittest.main()
