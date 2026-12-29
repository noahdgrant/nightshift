#!/usr/bin/env python3
"""Print the number of lines on stdin, as in `./count.py < notes.txt`.

Exits 0, or 1 when stdin is not UTF-8.
"""

import argparse
import io
import sys


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    text = io.TextIOWrapper(sys.stdin.buffer, encoding="utf-8", newline="\n")
    try:
        print(sum(1 for _ in text))
    except UnicodeDecodeError as e:
        sys.exit(f"stdin: {e}")


if __name__ == "__main__":
    main()
