"""Print every `key.keyboard.*` name Minecraft 26.3 knows, from its language file."""

import json
import zipfile

JAR = (
    r"C:\Users\kitti\AppData\Local\Packages"
    r"\FurimoeCo.Ltd.NekoLauncher_hc8dbrsvw3y60\LocalCache\Roaming\.neko-launcher"
    r"\versions\26.3\26.3.jar"
)

with zipfile.ZipFile(JAR) as archive:
    lang = json.loads(archive.read("assets/minecraft/lang/en_us.json"))

names = sorted(key for key in lang if key.startswith("key.keyboard."))
print(len(names))
for name in names:
    print(name, "=", lang[name])