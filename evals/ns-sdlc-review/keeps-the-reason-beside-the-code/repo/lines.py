#!/usr/bin/env python3
"""Say something about the lines on stdin."""

import argparse
import sys


def count(data: bytes) -> bytes:
    lines = data.decode("utf-8").count("\n")
    return f"{lines}\n".encode("utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True, metavar="<command>")
    commands.add_parser(
        "count",
        help="print the number of line feeds; exits 0, or 1 when stdin is not UTF-8",
    ).set_defaults(run=count)
    run = parser.parse_args().run
    try:
        sys.stdout.buffer.write(run(sys.stdin.buffer.read()))
    except ValueError as e:
        sys.exit(f"stdin: {e}")


if __name__ == "__main__":
    main()
