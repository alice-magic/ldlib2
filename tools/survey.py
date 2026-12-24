"""Group a Java source tree by top-level package, reporting size and file count."""
import collections
import os
import sys

root = sys.argv[1] if len(sys.argv) > 1 else r"C:\Users\kitti\mod-port\LDLib2-java\src\main\java\com\lowdragmc\lowdraglib2"

size = collections.Counter()
count = collections.Counter()
for dirpath, _, files in os.walk(root):
    key = os.path.relpath(dirpath, root).replace(os.sep, "/")
    if key == ".":
        key = "(root)"
    for name in files:
        size[key] += os.path.getsize(os.path.join(dirpath, name))
        count[key] += 1

for key, total in sorted(size.items(), key=lambda kv: -kv[1]):
    print(f"{key:44} {total // 1024:6} KB  {count[key]:4} files")
print(f"{'TOTAL':44} {sum(size.values()) // 1024:6} KB  {sum(count.values()):4} files")