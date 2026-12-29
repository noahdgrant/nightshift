import subprocess
import unittest
from pathlib import Path

COUNT = Path(__file__).parent.parent / "count.py"


def count(stdin: bytes, *args: str) -> tuple[int, bytes]:
    ran = subprocess.run([COUNT, *args], input=stdin, capture_output=True)
    return ran.returncode, ran.stdout


class Count(unittest.TestCase):
    def test_it_prints_the_number_of_lines(self):
        self.assertEqual(count(b"one\n\ntwo\n"), (0, b"3\n"))

    def test_text_that_is_not_utf_8_exits_1(self):
        self.assertEqual(count(b"\xff"), (1, b""))
