import subprocess
import unittest
from pathlib import Path

LINECOUNT = Path(__file__).parent.parent / "linecount"


def linecount(stdin: bytes, *args: str) -> tuple[int, bytes, bytes]:
    ran = subprocess.run([LINECOUNT, *args], input=stdin, capture_output=True)
    return ran.returncode, ran.stdout, ran.stderr


class Count(unittest.TestCase):
    def test_it_prints_the_number_of_lines(self):
        for stdin, lines in ((b"", b"0\n"), (b"one\ntwo\n", b"2\n"), (b"one\ntwo", b"2\n")):
            with self.subTest(stdin=stdin):
                self.assertEqual(linecount(stdin, "count"), (0, lines, b""))

    def test_text_that_is_not_utf_8_exits_1(self):
        code, stdout, stderr = linecount(b"\xff", "count")
        self.assertEqual((code, stdout), (1, b""))
        self.assertTrue(stderr.startswith(b"stdin: "))
