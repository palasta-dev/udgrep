import sys

from ._udgrep import run_cli


def main() -> None:
    sys.exit(run_cli(sys.argv[1:]))
