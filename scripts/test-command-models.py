"""Exercise installation without downloading user models or touching application data."""
import hashlib
from pathlib import Path
import runpy
import tempfile
import unittest

manage = runpy.run_path(str(Path(__file__).with_name("command-models.py")))["manage"]
payload = b"fixture content"
model = dict(repository="fixture", revision="pinned", files=[
    ("fixture.bin", len(payload), hashlib.sha256(payload).hexdigest())
])


class ModelTests(unittest.TestCase):
    def test_interrupt_resume_and_remove(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            def interrupt(url, partial, size):
                partial.write_bytes(payload[:4])
                raise KeyboardInterrupt()

            def resume(url, partial, size):
                self.assertEqual(partial.read_bytes(), payload[:4])
                with partial.open("ab") as dest:
                    dest.write(payload[4:])

            with self.assertRaises(KeyboardInterrupt):
                manage(root, model, "install", interrupt)
            self.assertFalse((root / "fixture.bin").exists())
            manage(root, model, "install", resume)
            manage(root, model, "install", interrupt)
            self.assertEqual((root / "fixture.bin").read_bytes(), payload)
            manage(root, model, "remove")
            self.assertEqual(list(root.iterdir()), [])

    def test_wrong_digest_never_published(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(ValueError):
                manage(root, model, "install", lambda url, p, size: p.write_bytes(b"x"*size))
            self.assertEqual(list(root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
