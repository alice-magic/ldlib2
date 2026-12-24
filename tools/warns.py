"""Print every warning from a cargo --message-format json log, with its first span."""
import io
import json
import sys

path = sys.argv[1] if len(sys.argv) > 1 else "clippy.json"
want = sys.argv[2] if len(sys.argv) > 2 else "warning"

for line in io.open(path, encoding="utf8", errors="replace"):
    if not line.startswith("{"):
        continue
    entry = json.loads(line)
    if entry.get("reason") != "compiler-message":
        continue
    message = entry["message"]
    if message["level"] != want:
        continue
    where = ""
    if message.get("spans"):
        span = message["spans"][0]
        where = f"{span['file_name']}:{span['line_start']}"
    print(f"{where:>40}  {message['message']}")