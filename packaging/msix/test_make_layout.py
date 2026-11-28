"""Unit tests for make_layout.py's path checks:  python -I packaging/msix/test_make_layout.py"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_layout  # noqa: E402


class UnderTests(unittest.TestCase):
    def test_plain_gguf_names_are_accepted(self):
        with tempfile.TemporaryDirectory() as root:
            p = make_layout.under(root, "starter-Q4_K_M.gguf")
            self.assertEqual(os.path.dirname(p), os.path.realpath(root))

    def test_escaping_or_odd_names_are_refused(self):
        with tempfile.TemporaryDirectory() as root:
            for bad in ["../starter.gguf", "..\\starter.gguf", "a/b.gguf", "a\\b.gguf",
                        "/abs.gguf", "C:\\x.gguf", "x.txt", "x.gguf.exe", ".gguf", "a..b/../c.gguf", ""]:
                with self.assertRaises(SystemExit, msg=bad):
                    make_layout.under(root, bad)

    def test_a_link_out_of_the_root_is_refused(self):
        with tempfile.TemporaryDirectory() as root, tempfile.TemporaryDirectory() as other:
            target = os.path.join(other, "x.gguf")
            open(target, "wb").close()
            link = os.path.join(root, "x.gguf")
            try:
                os.symlink(target, link)
            except (OSError, NotImplementedError):
                self.skipTest("cannot create symlinks here")
            with self.assertRaises(SystemExit):
                make_layout.under(root, "x.gguf")


class PackScriptTests(unittest.TestCase):
    def test_staging_folder_is_unique_and_cleaned_in_finally(self):
        here = os.path.dirname(os.path.abspath(__file__))
        with open(os.path.join(here, "pack.ps1"), encoding="utf-8") as f:
            ps = f.read()
        self.assertIn("[guid]::NewGuid()", ps)
        self.assertNotIn("'msix-parts'", ps)  # the shared, fixed folder name
        self.assertRegex(ps, r"finally\s*\{\s*Remove-Item \$parts ")
        # Nothing deletes $parts before the run's own folder exists.
        self.assertLess(ps.index("NewGuid"), ps.index("Remove-Item $parts"))


if __name__ == "__main__":
    unittest.main()
