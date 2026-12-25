"""Drives the built mod inside Neko Launcher's Horizon, from the command line.

    python tools/e2e.py deploy          put ldlib2.hmod into the instance, which is made if there is none
    python tools/e2e.py launch          start the game and wait until the player has spawned
    python tools/e2e.py ctl ARGS...     any horizon-ctl command
    python tools/e2e.py tour            use the panel as a player would, with a picture of each step
    python tools/e2e.py shot NAME       write docs/images/NAME.png
    python tools/e2e.py log             what the game's log says about mods
    python tools/e2e.py quit            save and exit

Adapted from the Axiom port's `tools/e2e.py`. The game listens on a socket of its own, so that another
Horizon running on this machine is never the one that is driven. `HORIZON_CTL`, `HORIZON_RES` and
`LDLIB2_INSTANCE` override the paths.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NEKO = Path(os.environ["LOCALAPPDATA"]) / (
    r"Packages\FurimoeCo.Ltd.NekoLauncher_hc8dbrsvw3y60\LocalCache\Roaming\.neko-launcher"
)
BUILD = "nightly-2026-12-20-c666da0-neko4"
CTL = Path(os.environ.get("HORIZON_CTL", NEKO / "horizon" / "builds" / BUILD / "horizon-ctl.exe"))
RES = Path(os.environ.get("HORIZON_RES", NEKO / "horizon" / "prepared" / BUILD))
INSTANCE = Path(os.environ.get("LDLIB2_INSTANCE", NEKO / "instances" / "ldlib2-rust"))
SOCKET = Path(os.environ["TEMP"]) / "horizon-control-ldlib2.json"
HMOD = ROOT / "crates" / "ldlib2-mod" / "target" / "horizon-mod" / "ldlib2.hmod"
ENABLED = "mod.ldlib2:true"
WORLD = "LDLib2Test"
LAUNCH_SECONDS = 240
RELOAD_SECONDS = 8


def ctl_command(*args: str) -> list[str]:
    return [str(CTL), "--socket", str(SOCKET), *args]


def environment() -> dict[str, str]:
    return {**os.environ, "HORIZON_HOME": str(INSTANCE)}


def last_line(text: str) -> object | None:
    """The JSON reply, which is the last line. None while there is no whole one."""
    try:
        return json.loads(text.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        return None


def ctl(*args: str) -> object:
    """Runs one horizon-ctl command and returns its reply. Ends the script when the command failed."""
    done = subprocess.run(
        ctl_command("--timeout", "60", *args),
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        env=environment(),
        cwd=ROOT,
    )
    reply = last_line(done.stdout)
    if done.returncode != 0 or reply is None:
        raise SystemExit(f"horizon-ctl {' '.join(args)} failed: {done.stdout}{done.stderr}")
    return reply


def deploy() -> None:
    mods = INSTANCE / "horizon-mods"
    mods.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(HMOD, mods / HMOD.name)
    manifest = INSTANCE / "horizon-mods.txt"
    lines = manifest.read_text(encoding="utf-8").splitlines() if manifest.exists() else []
    if ENABLED not in lines:
        manifest.write_text("\n".join([*lines, ENABLED]) + "\n", encoding="utf-8")
    print(f"deployed {HMOD.name} ({HMOD.stat().st_size} bytes) into {INSTANCE}")


def launch() -> None:
    """The game is a child of horizon-ctl and keeps its pipe open, so the reply goes to a file."""
    out = ROOT / "target" / "e2e-launch.json"
    out.parent.mkdir(exist_ok=True)
    options = ["--resources", str(RES), "--game-dir", str(INSTANCE)]
    world = ["--world", WORLD, "--seed", "1", "--creative", "--wait"]
    with out.open("w", encoding="utf-8") as handle:
        process = subprocess.Popen(
            ctl_command("launch", *options, *world),
            stdout=handle,
            stderr=subprocess.STDOUT,
            stdin=subprocess.DEVNULL,
            env=environment(),
            cwd=ROOT,
            creationflags=subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP,
        )
    for _ in range(LAUNCH_SECONDS):
        text = out.read_text(encoding="utf-8", errors="replace")
        reply = last_line(text)
        if reply is not None:
            print(json.dumps(reply)[:600])
            return
        if process.poll() is not None:
            raise SystemExit(f"launch failed:\n{text}")
        time.sleep(1)
    raise SystemExit("launch never answered")


def log() -> None:
    text = (INSTANCE / "logs" / "latest.log").read_text(encoding="utf-8", errors="replace")
    words = ("ldlib2", "mod ", "mods", "wasm", "panic", "error")
    for line in text.splitlines():
        if any(word in line.lower() for word in words):
            print(line[:600])


def shot(name: str) -> None:
    path = ROOT / "docs" / "images" / f"{name}.png"
    path.parent.mkdir(parents=True, exist_ok=True)
    ctl("screenshot", str(path))
    print(path)


def user_inputs() -> int:
    """How often a person touched the game's window, which the game tells apart from this script."""
    return ctl("input-log")["input"]["counts"]["user"]


def tour() -> None:
    """Points are in GUI pixels, as horizon-ctl takes them, and from the middle of the window, where the
    panel is. In a screenshot they are times the GUI scale.
    """
    width, height = ctl("ui")["gui_size"]
    from_middle = lambda x, y: (str(round(width / 2 + x)), str(round(height / 2 + y)))
    slider = [from_middle(x, -4) for x in (-68, -30, 10, 35)]
    button = from_middle(0, 14)

    before = user_inputs()
    # The resources are loaded again first, which the mod has to live through.
    ctl("key", "f3", "down")
    ctl("key", "t", "tap")
    ctl("key", "f3", "up")
    time.sleep(RELOAD_SECONDS)
    ctl("wait", "20")
    shot("panel-hud")
    ctl("key", "t", "tap")
    ctl("type", "/ldlib2")
    ctl("wait", "10")
    shot("command-completion")
    # The first closes only the list of commands.
    for _ in range(2):
        ctl("key", "esc", "tap")
        ctl("wait", "3")
    ctl("chat", "/ldlib2_screen_test panel")
    ctl("wait", "10")
    shot("panel-screen")
    ctl("drag-at", *(part for point in slider for part in point))
    ctl("wait", "5")
    shot("panel-slider-moved")
    for _ in range(3):
        ctl("click-at", *button)
        ctl("wait", "3")
    shot("panel-button-pressed")
    ctl("key", "esc", "tap")
    ctl("wait", "10")
    shot("panel-hud-after-screen")
    if user_inputs() != before:
        raise SystemExit("someone used the mouse or keyboard meanwhile: the pictures may show that, take them again")


def main(argv: list[str]) -> None:
    match argv:
        case ["deploy"]:
            deploy()
        case ["launch"]:
            launch()
        case ["ctl", *rest]:
            print(json.dumps(ctl(*rest), ensure_ascii=True)[:3000])
        case ["tour"]:
            tour()
        case ["shot", name]:
            shot(name)
        case ["log"]:
            log()
        case ["quit"]:
            print(json.dumps(ctl("quit")))
        case _:
            raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
