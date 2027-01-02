#!/usr/bin/env python3
"""Fails when a shipped Rust program is bigger than its limit (GP14).

    python3 rust/scripts/size_limits.py server rust/target/release/claudius
    python3 rust/scripts/size_limits.py native rust/app/target/release/claudius-app --arch x86_64
    python3 rust/scripts/size_limits.py --list

Give it the program of a release build (`strip` is in both release profiles),
where a workflow makes one anyway: it builds nothing and only reads the file's
size. `test_size_limits.py` tests it without a build.

A limit is the size measured when it was set plus about 5%. When a change
passes it on purpose, raise it here and say why in the commit; after a saving,
lower it.
"""

import argparse
import os
import platform
import sys

# Bytes (MB = 10^6), by program and architecture.
LIMITS = {
}


def check(program: str, arch: str, size: int) -> tuple[bool, str]:
    """Whether `size` is fine, and the line to print."""
    limit = LIMITS[program][arch]
    line = f"{program} ({arch}): {size / 1e6:.1f} MB, limit {limit / 1e6:.1f} MB"
    if size <= limit:
        return True, f"{line}, {(limit - size) / 1e6:.1f} MB left"
    return False, (
        f"{line}, {(size - limit) / 1e6:.1f} MB too big. Look for a new dependency or "
        "feature, a file built in twice, or a build without `strip` and "
        "`codegen-units = 1`. If the size is wanted, raise LIMITS in "
        "rust/scripts/size_limits.py and say why in the commit."
    )


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Checks a program against its size limit.")
    parser.add_argument("program", nargs="?", choices=sorted(LIMITS))
    parser.add_argument("file", nargs="?")
    parser.add_argument("--arch", choices=["arm64", "x86_64"], default=platform.machine())
    parser.add_argument("--list", action="store_true", help="print the limits and stop")
    args = parser.parse_args(argv)
    if args.list:
        for program, limits in LIMITS.items():
            for arch, limit in limits.items():
                print(f"{program} ({arch}): {limit / 1e6:.1f} MB")
        return 0
    if not args.program or not args.file:
        parser.error("give a program and its file, or --list")
    if args.arch not in LIMITS[args.program]:
        parser.error(f"no limit for {args.program} on {args.arch}")
    try:
        size = os.stat(args.file).st_size
    except OSError as e:
        print(f"::error::no program to check: {e}")
        return 2
    ok, line = check(args.program, args.arch, size)
    print(line if ok else f"::error title=The program is too big::{line}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
