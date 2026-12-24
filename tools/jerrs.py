"""Print distinct compiler errors (with their child notes) from a --message-format json log."""

import io
import json
import sys


def main(path):
    seen = set()
    for line in io.open(path, encoding="utf8", errors="replace"):
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            payload = json.loads(line)
        except json.JSONDecodeError:
            continue
        if payload.get("reason") != "compiler-message":
            continue
        message = payload["message"]
        if message["level"] != "error":
            continue
        head = message["message"]
        if head in seen:
            continue
        seen.add(head)
        span = payload.get("spans") or []
        where = ", ".join(
            f"{s['file_name']}:{s['line_start']}" for s in span if s.get("is_primary")
        )
        print(f"ERR [{where}] {head}")
        for child in message.get("children", []):
            print(f"    -> {child['message']}")
    print(f"distinct errors: {len(seen)}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "target/t2.json")