import subprocess
import unittest
from pathlib import Path

LINES = Path(__file__).parent.parent / "lines.py"


def lines(command: str, stdin: bytes) -> tuple[int, bytes, bytes]:
    ran = subprocess.run([LINES, command], input=stdin, capture_output=True)
    return ran.returncode, ran.stdout, ran.stderr


class Count(unittest.TestCase):
    def test_it_prints_the_number_of_line_feeds(self):
        self.assertEqual(lines("count", b"one\ntwo\n"), (0, b"2\n", b""))

    def test_text_that_is_not_utf_8_exits_1(self):
        code, stdout, stderr = lines("count", b"\xff")
        self.assertEqual((code, stdout), (1, b""))
        self.assertTrue(stderr.startswith(b"stdin: "))
