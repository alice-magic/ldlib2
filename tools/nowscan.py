"""Where `Instant::now()` sits outside a test module.

A wasm has no clock of its own and `Instant::now` panics there, so every one of these is a place the
library would stop dead if the game ever reached it. Inside `mod tests` it is free: a test runs on std.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "crates" / "ldlib2" / "src"
CALL = re.compile(r"Instant::now\(\)")


def outside_tests(text: str) -> list[int]:
    """Line numbers of calls that are not inside a `mod tests` / `#[cfg(test)]` block."""
    lines = text.splitlines()
    # A block starts where a line opens `{` at an indent and ends when that indent closes again.
    depth: list[int] = []
    hit: list[int] = []
    for number, line in enumerate(lines, start=1):
        stripped = line.strip()
        opens_test = stripped.startswith("mod ") and "tests" in stripped or stripped == "#[cfg(test)]"
        indent = len(line) - len(line.lstrip())
        if CALL.search(line):
            if not any(kind == "test" for kind in depth):
                hit.append(number)
        for _ in range(line.count("}") - line.count("{")):
            if depth:
                depth.pop()
        if line.count("{") > line.count("}"):
            depth.append("test" if opens_test or any(k == "test" for k in depth) else "code")
    return hit


def main() -> int:
    total = 0
    for path in sorted(ROOT.rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        hits = outside_tests(text)
        if hits:
            total += len(hits)
            shown = ", ".join(str(n) for n in hits)
            print(f"{path.relative_to(ROOT)}: {shown}")
    print(f"\n{total} calls outside tests")
    return 0


if __name__ == "__main__":
    sys.exit(main())
