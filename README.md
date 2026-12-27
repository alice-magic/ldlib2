# LDLib2 in Rust

[LDLib2](https://github.com/Low-Drag-MC/LDLib2) by Low Drag MC, a Java and Kotlin library for Minecraft mods, ported to
Rust: UI with layout and stylesheets, synced and saved data, an inspector, node graphs and an in-game editor. It is a
port of 2.2.52 (NeoForge, Minecraft 1.21.1), in two parts:

| Crate | |
|---|---|
| [`crates/ldlib2`](crates/ldlib2/src/lib.rs) | The library. It knows no game, so `cargo test` covers it on its own |
| [`crates/ldlib2-mod`](crates/ldlib2-mod/src/lib.rs) | `mod-ldlib2`, which puts the library into Minecraft as a mod for [Horizon](https://playhorizon.dev/docs/make-a-mod) |

**To write a mod with it, read [docs/README.md](docs/README.md).** It has a page for each system, and says where each
page of the [Java docs](https://low-drag-mc.github.io/LowDragMC-Doc/en/ldlib2/) went.

![The panel of the mod, opened as a screen in Minecraft](docs/images/panel-screen.png)

## At a glance

| | |
|---|---|
| Version | 0.1.1, LGPL-3.0-only, as LDLib2 is |
| Ported from | LDLib2 2.2.52 (Low Drag MC, NeoForge, Minecraft 1.21.1) |
| Runs on | [Horizon](https://playhorizon.dev) for Minecraft 26.3; one `.hmod` runs on 26.3 and 26.4.1 |
| Toolchain | Rust edition 2024, rustc 1.99.1, `wasm32-unknown-unknown` for the mod |
| Size | ~166k lines of Rust in the two crates, plus 22k lines of tests and 409 of benches |
| Tests | 2,184 `#[test]`: 1,704 in the library's own modules, 458 under `tests/`, 22 in the seam |
| Release | [v0.1.1](https://github.com/alice-magic/ldlib2/releases/tag/v0.1.1), with `ldlib2.hmod` and its SHA-256 |

## What runs in Minecraft

In game: the library's **UI, themes, commands, mouse and keyboard input**, its **textures and sprites**, and its **UI
editor**. `/ldlib2_screen_test panel` opens one panel with a label, a slider and a button, themed by `dusk.lss`;
`/ldlib2_editor` opens the editor with an XML project in it, and closing it asks about the project and writes down where
its panes were. The editor's chrome is opaque and its icons are drawn: every image under `textures/gui` is read out of
the game's GUI atlas once per load, and a sprite is drawn with `DrawContext::sprite`. Its resource strip is an asset
browser over `config/ldlib2/ldlib2/assets`, with a tab per kind of resource. The pictures in
[docs/images](docs/images) are of the game.

What an editor writes goes to the game's own files. [`FileUtility`](crates/ldlib2/src/utils/files.rs) asks a
[`FileStore`](crates/ldlib2/src/utils/files.rs) rather than `std::fs`, and
[`crates/ldlib2-mod/src/files.rs`](crates/ldlib2-mod/src/files.rs) installs the game's `ConfigFiles` there, rooted at
`config/ldlib2/`. A process gets `std::fs` unless it says otherwise.

**Not in game yet:**

- Menus and block renderers. The library has both, and the mod registers none with the game.
- A tiled sprite. No theme sets a wrap mode, so `Material::Tiled` is not drawn.
- Packs in the asset browser. `PackAssets::default` holds no layers, so what the browser lists is the game's own
  `config/ldlib2/ldlib2/assets` and nothing a mod or a resource pack ships.

## What is missing

- **`integration/`**: JEI, REI, EMI and KubeJS. They are mods for the JVM, and there is none here. This is deliberate.
- **Most of `core/mixins/`**, for the same reason: the host calls the library, and nothing is patched.
- **Some of the look.** The `DrawContext` that the Horizon SDK gives a mod for its GUI has no shader, rotation, bold or
  offscreen layer. So rounded boxes are cut into triangles, and layers are skipped.

## Layout

```
Cargo.toml            the workspace: version 0.1.1, LGPL-3.0-only, and the wasm-bindgen patch below
benches/              seven benches, with nothing but std to time them
crates/
  ldlib2/             the library — no game dependency
    src/              265 files, ~163k lines
    tests/            458 tests, in six suites
  ldlib2-mod/         mod-ldlib2, the seam — 8 files, 2,365 lines
    assets/           123 files: the dusk.lss theme, 754 lang keys, 121 textures
    src/              lib, seam, keys, host, files, draw, panel, editor
  wasm-bindgen/       stands in for wasm-bindgen, in Rust, because the game has no JavaScript
  wasm-bindgen-macro/ its proc macro
docs/                 the pages, one per system, and docs/images of the game
tools/                e2e.py drives the built mod in a real game; the rest read logs and surveys
.horizon/sdk/         the pinned Horizon SDK, tracked in git (see "The SDK in git" below)
```

The library's packages, and what each is:

| Package | Files | Lines | |
|---|---:|---:|---|
| [`gui`](crates/ldlib2/src/gui) | 65 | 47,694 | UI, layout, LSS stylesheets, elements, screens, HUDs, menus, slots, textures |
| [`nodegraph`](crates/ldlib2/src/nodegraph) | 58 | 28,744 | Graphs, nodes, ports, wires, variables, the canvas |
| [`editor`](crates/ldlib2/src/editor) | 39 | 26,240 | The in-game editor: projects, dock, windows, resources, keymaps, settings |
| [`utils`](crates/ldlib2/src/utils) | 23 | 8,542 | Assets, XML, colour, history, search, animation, text, tags |
| [`client`](crates/ldlib2/src/client) | 16 | 7,701 | The client half: hosts, commands, HUD, fonts, windows, renderers, scenes |
| [`configurator`](crates/ldlib2/src/configurator) | 10 | 7,398 | The inspector, and rows for your own types |
| [`uitest`](crates/ldlib2/src/uitest) | 19 | 6,242 | Driving a UI as a user would, without a game |
| [`syncdata`](crates/ldlib2/src/syncdata) | 16 | 5,906 | Synced and saved fields, RPC, holders |
| [`math`](crates/ldlib2/src/math) | 13 | 2,599 | Rects, transforms, curves, gradients, noise, easing |
| root (`async`, `core`, `misc`, `networking`, `registry`) | 6 | 2,930 | `Platform`, `Client`/`Server`, items and fluids, RPC, registries |

Every module names the Java class it reproduces in its `//!` header, and the deviations are written down where they
happen rather than hidden. `cargo doc -p ldlib2 --open` shows them.

## Build, test and run

```sh
cargo test -p ldlib2 -p mod-ldlib2
cargo clippy -p ldlib2 -p mod-ldlib2 --all-targets
cargo bench -p ldlib2
```

Name the two crates. `--workspace` also compiles the tests of the vendored `horizon-mod-api`, and those do not build.

`cargo bench` first lists every unit test as `ignored`. `cargo bench -p ldlib2 --bench '*'` leaves that out.

The mod is a wasm, which `cargo horizon-mod` builds. On the machine this port is made on, that tool is **not on `PATH`**.
It is `C:\Users\kitti\Documents\GitHub\horizon-neko\target\release\cargo-horizon-mod.exe`, so in Git Bash:

```sh
export PATH="/c/Users/kitti/Documents/GitHub/horizon-neko/target/release:$PATH"
cd crates/ldlib2-mod
cargo horizon-mod build --wasm
```

That writes `crates/ldlib2-mod/target/horizon-mod/ldlib2.hmod`.
Getting started says [how to get the tool](docs/getting-started.md#what-you-need) elsewhere, and
[how to install the mod and run it](docs/getting-started.md#install-and-run).

### The wasm trap

`uuid` only compiles for `wasm32-unknown-unknown` with a source of randomness, which here is its `js` feature. But `js`
imports JavaScript, and Horizon has none: the mod builds and packs, and then the game refuses it with
`imports …__wbindgen…`. So [`crates/wasm-bindgen`](crates/wasm-bindgen/src/lib.rs) takes the place of the real crate
through `[patch.crates-io]`, and answers those imports in Rust. **Remove that crate or the patch, and the game refuses the
mod again**, though it still builds. A mod in a workspace of its own has to
[repeat the patch](docs/getting-started.md#the-mod-crate).

### The SDK in git

`.horizon/sdk/` is the Horizon SDK the manifest pins (`sdk = "c666da0ce8ba97d5542e9d321d40f9df10455e29"`, game 26.3,
API 0.2), and it is **tracked**: 2,020 of the repository's 2,573 files. A bare clone therefore builds without fetching
anything first. `crates/ldlib2-mod/.horizon/` is a second copy the tooling makes inside the mod crate, and it is
ignored; so is `crates/ldlib2-mod/config/`, which is what the mod's own tests write.

## Install the mod

1. Use Horizon for Minecraft 26.3 or 26.4.1. One package runs on both.
2. Put `ldlib2.hmod` into `horizon-mods/` in the game folder, the one with `options.txt`.
3. Add the line `mod.ldlib2:true` to `horizon-mods.txt` in that folder, and start the game.

Then `/ldlib2_screen_test panel` and `/ldlib2_editor` in a world.

## Try it in a game, from the command line

[`tools/e2e.py`](tools/e2e.py) drives the built mod inside Neko Launcher's Horizon, so a change can be seen without a
hand on the keyboard. It uses the instance `instances/ldlib2-rust` and the world `LDLib2Test`, and talks to the game
over a socket of its own, so another Horizon running on the machine is never the one that is driven.

```sh
python tools/e2e.py deploy     # put ldlib2.hmod into the instance, making it if there is none
python tools/e2e.py launch     # start the game and wait until the player has spawned
python tools/e2e.py tour       # use the panel as a player would, with a picture of each step
python tools/e2e.py shot NAME  # write docs/images/NAME.png
python tools/e2e.py log        # what the game's log says about mods
python tools/e2e.py quit       # save and exit
```

`HORIZON_CTL`, `HORIZON_RES` and `LDLIB2_INSTANCE` override the paths. The rest of `tools/` reads logs and surveys:
`errs.py` prints each distinct compiler error once, `jerrs.py` and `warns.py` do the same from a
`--message-format json` log, `nowscan.py` finds every `Instant::now()` outside a test module (a wasm has no clock of
its own, and each of those is a place the library would stop dead), `keysurvey.py` lists the key names Minecraft 26.3
knows, and `survey.py` groups a Java source tree by package.

## Benchmarks

What `cargo bench -p ldlib2` printed on an AMD Ryzen 7 5800X3D with Windows 11, rustc 1.98.1 and the `bench` profile. It
is native code on one thread. **The mod runs as wasm in the game, which was not measured**, and neither was the Java
original.

The machine was not idle: several game clients were running. Other work only ever adds time, so *Fastest* is the closest
to what the code costs. It is the lowest of three runs, and *Median* is the middle one of their three medians. Single
runs were up to twice as slow, so do not read much into a small difference.

| Module | Case | Fastest | Median |
|---|---|---:|---:|
| `utils::assets` | A reference is resolved among 100 mounts, without the disk | 2.30 µs | 4.12 µs |
| `utils::assets` | A file is found in the top one of 8 packs | 373.00 µs | 569.27 µs |
| `utils::assets` | A file is found in the last one of 8 packs | 491.45 µs | 860.60 µs |
| `utils::assets` | A file is found in none of 8 packs | 230.78 µs | 348.94 µs |
| `utils::assets` | 8 packs with 100 files each are indexed | 2.87 ms | 4.19 ms |
| `gui` | 12 elements are built, styled and laid out | 41.02 µs | 93.09 µs |
| `gui` | The root of 12 elements changes its width, and all follow | 10.23 µs | 17.21 µs |
| `gui` | One of 12 elements changes its width | 9.54 µs | 13.25 µs |
| `gui` | A frame of 12 elements in which nothing changed | 23.4 ns | 31.0 ns |
| `gui` | 111 elements are built, styled and laid out | 367.65 µs | 698.89 µs |
| `gui` | The root of 111 elements changes its width, and all follow | 87.02 µs | 147.06 µs |
| `gui` | One of 111 elements changes its width | 17.81 µs | 29.18 µs |
| `gui` | A frame of 111 elements in which nothing changed | 23.2 ns | 43.9 ns |
| `gui` | 1101 elements are built, styled and laid out | 4.02 ms | 10.49 ms |
| `gui` | The root of 1101 elements changes its width, and all follow | 851.45 µs | 1.64 ms |
| `gui` | One of 1101 elements changes its width | 104.91 µs | 180.84 µs |
| `gui` | A frame of 1101 elements in which nothing changed | 23.4 ns | 41.3 ns |
| `nodegraph` | A graph of 15 nodes is evaluated | 7.71 µs | 12.01 µs |
| `nodegraph` | A graph of 15 nodes is built and wired | 79.59 µs | 162.44 µs |
| `nodegraph` | A graph of 127 nodes is evaluated | 65.12 µs | 105.57 µs |
| `nodegraph` | A graph of 127 nodes is built and wired | 589.26 µs | 1.01 ms |
| `nodegraph` | A graph of 1023 nodes is evaluated | 590.40 µs | 833.09 µs |
| `nodegraph` | A graph of 1023 nodes is built and wired | 5.94 ms | 10.19 ms |
| `math::noise` | One octave of noise is sampled | 23.4 ns | 41.3 ns |
| `math::noise` | Six octaves are sampled on one axis | 149.1 ns | 256.3 ns |
| `math::noise` | Six octaves are sampled on two axes | 147.5 ns | 220.7 ns |
| `math::noise` | Six octaves are sampled on three axes | 148.0 ns | 213.0 ns |
| `syncdata` | 10 entries are written to bytes | 4.18 µs | 5.67 µs |
| `syncdata` | 10 entries are read from bytes | 4.90 µs | 9.13 µs |
| `syncdata` | 100 entries are written to bytes | 43.05 µs | 70.98 µs |
| `syncdata` | 100 entries are read from bytes | 47.92 µs | 96.34 µs |
| `syncdata` | 1000 entries are written to bytes | 408.13 µs | 792.56 µs |
| `syncdata` | 1000 entries are read from bytes | 481.59 µs | 916.10 µs |
| `syncdata` | The wire format alone writes those 1000 | 46.72 µs | 84.55 µs |
| `syncdata` | The wire format alone reads those 1000 | 414.85 µs | 713.70 µs |
| `syncdata` | JSON text of those 1000 is written | 94.47 µs | 186.07 µs |
| `syncdata` | JSON text of those 1000 is read | 529.16 µs | 734.85 µs |
| `gui::sync` | The strategy is None, and nothing is looked at | 500.0 ns | 764.7 ns |
| `gui::sync` | The strategy is ChangedPeriodic, and nothing changed | 2.50 µs | 3.44 µs |
| `gui::sync` | The strategy is ChangedPeriodic, and all changed and are sent | 14.29 µs | 28.47 µs |
| `gui::sync` | The strategy is Always, and all are sent unchanged | 12.88 µs | 23.82 µs |
| `gui::sync` | The other side accepts the packet | 18.68 µs | 38.88 µs |
| `gui::sync` | The other side refuses the packet | 21.33 µs | 46.92 µs |

What to know about them:

- **Noise** costs the same for one axis as for three, for a missing axis is still computed, as in Java. The seed slides
  the field: a sample with seed 4 is on average 0.3101 away from the one with seed 0 at the same point, and 0 away
  from the one 4 further along each axis.
- **Layout** is styles and layout together, as a screen has them, of boxes without text. How wide a text is comes from
  the game's font.
- **syncdata** has entries of a number, a name, a weight and a flag. A thousand of them are 57829 bytes, and 81167 as JSON
  text.
- **nodegraph** does not run a graph itself. The evaluator is the bench's own, after the one in
  [docs/nodegraph.md](docs/nodegraph.md).
- **assets** asks the disk with every lookup, so all but the first row depend on the file system.
- **gui::sync** is one tick of 100 numbers.

The benches are in [`benches/`](benches), with nothing but `std` to time them.

## License

LGPL-3.0-only, as LDLib2 is.
