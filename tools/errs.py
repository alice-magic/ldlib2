"""Runs cargo and prints each distinct error once, with its first source line."""

import re
import subprocess
import sys

cmd = sys.argv[1:] or ["cargo", "test", "-p", "ldlib2"]
done = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
text = (done.stdout or "") + (done.stderr or "")

pattern = re.compile(r"^([^\s:]+\.(?:rs|toml)):(\d+):(\d+): (error[^:]*(?:: [^\n]*)?)", re.M)
seen = {}
order = []
for match in pattern.finditer(text):
    key = match.group(4)[:100]
    if key not in seen:
        seen[key] = f"{match.group(1)}:{match.group(2)}"
        order.append(key)

print(f"exit {done.returncode}  distinct errors {len(order)}")
for key in order:
    print(f"  {seen[key]:<44} {key}")

other = [line for line in text.splitlines() if line.startswith("error") and not pattern.match(line)]
for line in dict.fromkeys(other):
    print(f"  {'':<44} {line}")