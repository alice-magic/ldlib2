# Getting started

From nothing to a mod with an LDLib2 UI in it.

- [What you need](#what-you-need) · [A first UI](#a-first-ui) · [The mod crate](#the-mod-crate) · [The manifest](#the-manifest)
- [Build](#build) · [The .hmod](#the-hmod) · [Install and run](#install-and-run) · [Drive the game](#drive-the-game)
- [Check before you share](#check-before-you-share) · [When it does not work](#when-it-does-not-work)

## What you need

| | |
|---|---|
| Rust | 1.95 or newer for the tool. A wasm build uses its own pinned Rust, 1.99.1, which the first build installs through [rustup](https://rustup.rs) |
| `cargo-horizon-mod` | `cargo install --locked --git https://github.com/horizon-rust/horizon --rev <sdk commit> cargo-horizon-mod` |
| A Horizon install | The game build your mod is pinned to |
| This repository | `ldlib2` is not on crates.io (`publish = false`), so it is a path or git dependency |

Use the `cargo-horizon-mod` of the game build you target: the book warns that an older tool names `std` differently and
the game then refuses the mod.

On the machine this port is made on, the tool is built from source and **not on `PATH`**:

```bat
set "PATH=C:\Users\kitti\Documents\GitHub\horizon-neko\target\release;%PATH%"
cargo horizon-mod
```

```sh
# the same, in Git Bash
export PATH="/c/Users/kitti/Documents/GitHub/horizon-neko/target/release:$PATH"
```

| Command | What it does |
|---|---|
| `new <path> [--name N] [--template content\|native\|wasm]` | A new project, pinned to a build |
| `build --wasm` | Compiles to `mod.wasm`, writes `[wasm]` into the manifest, packs the `.hmod` |
| `check` | Checks the project against the pinned SDK, natively and for wasm |
| `check <file.hmod>` | What the registry runs on a submission |
| `hooks <text> [--all]` | Searches the pinned build's hooks, offline |
| `fits [<file.hmod>] [--build <name>]` | Whether the mod fits another build |
| `update [--horizon <build>]` | Moves the pin, and lists what breaks |
| `sdk diff <build> <build>` | What changed between two builds |
| `run [--game <horizon-client>]` | **Content mods only.** In a folder with a `Cargo.toml` it stops with an error |
| `internals`, `use-jar`, `wasm-std`, `registry` | Not needed for this |

There is no `test` subcommand. Tests run with plain `cargo test`.

## A first UI

Start in a test and not in the game. The library needs no game, so a UI can be made, clicked and checked in
milliseconds. This is the original's Tutorials 1 to 5 in one:

```rust
use std::cell::Cell;
use std::rc::Rc;

use ldlib2::gui::ui::elements::bind_source;
use ldlib2::gui::ui::elements::range::ProgressBar;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::widget::EventKind;
use ldlib2::uitest::{RunConfig, Scenario, run};

const COUNTER: &str = r#"<ui>
    <style>
        #root { width: 100; padding-all: 7; gap-all: 5; }
        #root label { horizontal-align: center; }
    </style>
    <root id="root">
        <label id="said"/>
        <button id="more" text="+"/>
        <progress-bar id="bar"/>
    </root>
</ui>"#;

#[test]
fn a_click_counts() {
    let counter = Scenario::new("counter", "mymod", |t| {
        let ui = t.stage.load(COUNTER)?;
        let count = Rc::new(Cell::new(0));

        let more = ui.root.find("more").expect("it is in the file");
        let clicked = Rc::clone(&count);
        more.on(EventKind::Click, move |_| clicked.set(clicked.get() + 1));

        let said = ui.root.find("said").expect("it is in the file");
        let shown = Rc::clone(&count);
        bind_source::<TextElement>(&said, move || {
            Text::literal(format!("Count: {}", shown.get()))
        });
        let bar = ui.root.find("bar").expect("it is in the file");
        let shown = Rc::clone(&count);
        bind_source::<ProgressBar>(&bar, move || shown.get() as f32 / 100.0);

        t.open("counter", ui)?;
        t.click("#more")?;
        t.click("#more")?;
        t.wait_ticks(1)?;
        t.check_equals("two clicks", 2, count.get());
        t.check_text("#said", "Count: 2");
        Ok(())
    });
    let report = run(&RunConfig::default(), &[counter]);
    assert!(report.is_pass(), "{}", report.summary());
}
```

`Scenario` is Java's `UIScenario`. Each step returns before the next begins, so there is no builder. See
[`uitest`](../crates/ldlib2/src/uitest/mod.rs).

The same kind of tree in code. Java's `new Label()` takes a [`Toolkit`](../crates/ldlib2/src/gui/ui/elements/mod.rs)
here, for a label has to be able to ask how wide a text is:

```rust
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::gui::ui::widget::{Plain, UI};

pub fn first_ui(kit: &Toolkit) -> UI {
    let title = TextElement::label(kit);
    title.set_text(Text::literal("My First UI"));

    let button = Button::new(kit);
    button.set_text(Text::literal("Click Me!"));

    let image = kit.element(Plain);
    image.layout().width(80.0).height(80.0);
    if let Some(icon) = Texture::parse("sprite(ldlib2:textures/gui/icon.png)") {
        image.style().set_background(icon);
    }

    let root = kit.element(Plain);
    root.set_id("root");
    root.layout().padding_all(7.0).gap_all(5.0);
    root.add_child(&kit.element(title));
    root.add_child(&kit.element(button));
    root.add_child(&image);
    UI::new(root, Vec::new())
}
```

| Java | Rust |
|---|---|
| `new UIElement()` | `kit.element(Plain)` |
| `new Button()`, which *is* a `UIElement` | `Button::new(kit)` is the widget, and `kit.element(button)` the element it is in |
| `(Button) element` | `element.widget::<Button>()`, an `Option` |
| `.layout(l -> l.width(80))` | `.layout().width(80.0)` |
| `.style(s -> s.background(…))` | `.style().set_background(…)` |
| `.lss("width", 80)` | `.style().lss("width", "80")`, false when the name or the value is unknown |
| `setText("My First UI")` | `set_text(Text::literal("My First UI"))`. A bare `&str` is a **translation key** |
| `ModularUI.of(ui)` | `Client::run`, or `Client::open_screen`, which does it |

> **Themes are files.** The ten themes of the Java mod (`ldlib2:lss/gdp`, `…/mc`, `…/modern` …) and all its textures are
> resources, and the `ldlib2` crate ships none. Without them a UI works and looks bare. To use one, put its `.lss` and
> images into the `assets/` of your mod and answer `ClientHost::stylesheet_files` with it. Of the ten this repository
> has only `dusk.lss`. The others are in the resources of the Java mod.

![The same UI on the game's screen](images/panel-screen.png)
<!-- panel-screen.png: the panel of mod-ldlib2 opened as a screen in Horizon, with a theme -->

## The mod crate

`cargo horizon-mod new mymod --template wasm` makes the project and fetches the SDK into `.horizon/sdk/`. Add the
library to its `Cargo.toml`:

```toml
[package]
name = "mymod"
version = "0.1.0"
edition = "2024"

[dependencies]
horizon-mod-api = { path = ".horizon/sdk/api/crates/horizon-mod-api" }
ldlib2 = { path = "../ldlib2/crates/ldlib2" }
glam = "0.30"
log = "0.4"

# See "uuid and JavaScript" below.
[patch.crates-io]
wasm-bindgen = { path = "../ldlib2/crates/wasm-bindgen" }

[package.metadata.horizon]
sdk = "c666da0ce8ba97d5542e9d321d40f9df10455e29"
```

`unverified`: this exact file, for a project outside this repository. It is put together from
[`crates/ldlib2-mod/Cargo.toml`](../crates/ldlib2-mod/Cargo.toml) and the workspace's, which do build.

The library name of `horizon-mod-api` is `mod_api`. The smallest mod is what
[`mod-ldlib2`](../crates/ldlib2-mod/src/lib.rs) began as:

```rust
use mod_api::*;

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {}
```

`#[horizon_mod]` marks the one `impl Hooks` of the crate and subscribes the mod to the hooks it implements. What to put
into them is [horizon-mod.md](horizon-mod.md).

> ### ⚠ `uuid` and JavaScript
>
> The library makes ids with `uuid`. On `wasm32-unknown-unknown` that crate does not compile unless it is told where
> randomness comes from, and the root [`Cargo.toml`](../Cargo.toml) says `features = [… "js"]` for that reason since
> `1f3b349`. **Do not remove it**: the wasm build stops with *"to use `uuid` on `wasm32-unknown-unknown`, specify a source
> of randomness"*. On every other target it does nothing.
>
> It is only half of the answer. `js` means "ask JavaScript", and Horizon has none: a `mod.wasm` with those imports
> builds, packs, and is **refused by the game** when it loads. So the workspace puts a crate of its own,
> `crates/wasm-bindgen` (added after `1f3b349`), in the place of the real one, which answers from the game's clock.
>
> `[patch.crates-io]` only counts in the **top** `Cargo.toml` of a build. A mod in a workspace of its own has to repeat
> it, as above, and has to call `wasm_bindgen::host::stir(host.millis())` in every tick: before the first call there is no
> randomness, and `Uuid::new_v4` panics.

## The manifest

`horizon-mod.toml`, next to `Cargo.toml`. This is [`mod-ldlib2`'s](../crates/ldlib2-mod/horizon-mod.toml):

```toml
id = "ldlib2"
name = "ldlib2-rust"
version = "0.1.0"
description = "Low Drag Lib2: UI, layout, synchronised data, node graphs and the in-game editor framework, as a Horizon mod."
authors = ["lowdragmc", "Aomsin"]
api = "0.2"
side = "both"
capabilities = ["registries"]
ported_from = { id = "ldlib2", version = "2.2.52", license = "LGPL-3.0-only", url = "https://github.com/Low-Drag-MC/LDLib2" }

[wasm]
sha512 = "…"
toolchain = "1.99.1 58cf8f9c35b355199727627d07ae34a4e2846d67"
```

| Key | |
|---|---|
| `id` | 1 to 64 of `a-z`, `0-9` and `_`. It is also the namespace of `assets/<id>/`, the name of the `.hmod`, and what `mod_screen_open` is called with. The id and the version come from here and not from Cargo |
| `api` | Exactly `"0.2"` |
| `side` | `"client"` (the default), `"both"` or `"server"`. A synced menu needs `"both"` |
| `capabilities` | `["registries"]` |
| `ported_from` | Which mod this is a port of. For ports only |
| `[wasm]` | Written by `build --wasm`. Never edit it. It changes with every build, so expect it in `git status` |
| `[native]` | Native mods only. A mod has one of the two |

An unknown key is an error. The pin to a game build is in `Cargo.toml`, as `[package.metadata.horizon] sdk`. All fields
are in [Horizon's manifest page](https://playhorizon.dev/docs/mod-manifest).

**License.** LDLib2 is LGPL-3.0-only, and so is this port. A mod that links it has to follow that.

## Build

From the folder of the **mod crate**, not the workspace root:

```bat
cd crates\ldlib2-mod
cargo horizon-mod build --wasm
```

It takes about 7 minutes from cold, since it builds `std` too. It

1. compiles the crate for `wasm32-unknown-unknown` with the pinned toolchain,
2. writes `mod.wasm` next to `horizon-mod.toml`,
3. records its hash in `[wasm]`,
4. packs `crates/ldlib2-mod/target/horizon-mod/ldlib2.hmod`. That is the `target` of the mod crate, and not the
   workspace's.

`mod.wasm` and `target/` are build output and stay out of git.

A fresh clone of this repository has the SDK: `.horizon/` at the root is tracked here on purpose, because the path
dependency has to resolve before any tool has run. In a project of your own follow Horizon's advice and ignore it.
`cargo horizon-mod check` fetches it again.

**Why wasm.** A native mod's package is its source, compiled on the player's machine, and holds the mod crate alone. A
path dependency beside it is not in there. A wasm package has the finished `mod.wasm`, with the library in it.

## The .hmod

A zip without a top folder:

```text
ldlib2.hmod
├── horizon-mod.toml
├── Cargo.toml
├── src/lib.rs
├── mod.wasm
├── uses.json        what of the mod API it uses, for `fits`
├── assets/<id>/     if there are any
└── data/<id>/
```

The one built from `1f3b349` is 3.8 MB, with 17 MB of `mod.wasm` in it. The game takes a `mod.wasm` of up to 64 MiB.

## Install and run

Copy the `.hmod` into `horizon-mods/` of the game folder, and add a line to `horizon-mods.txt` beside `options.txt`. A
mod that is copied in by hand is off until that line is there:

```text
mod.ldlib2:true
```

With Neko Launcher the game folder is an instance:

```text
%LOCALAPPDATA%\Packages\FurimoeCo.Ltd.NekoLauncher_hc8dbrsvw3y60\LocalCache\Roaming\.neko-launcher\
├── horizon\builds\<build>\       horizon-client.exe, horizon-ctl.exe
├── horizon\prepared\<build>\     the game's resources, for --resources
└── instances\<name>\             horizon-mods\, horizon-mods.txt, logs\
```

Take the build with the commit your `sdk` is pinned to. For `c666da0…` that is
**`nightly-2026-12-20-c666da0-neko4`**. Two others are installed beside it, `…-c666da0-neko3` and
`nightly-2026-12-24-ee172b7-neko4`, and the last is a different SDK.

Then start the game and look at **Options > Mods**. A mod that could not load is there with the reason in red.

![The mod in Options > Mods](images/mods-screen.png)
<!-- mods-screen.png: Horizon's Options > Mods page with the row "ldlib2-rust" selected -->

## Drive the game

`horizon-ctl` starts a game and plays it from a terminal, which makes the loop scriptable:

```bat
set "NEKO=%LOCALAPPDATA%\Packages\FurimoeCo.Ltd.NekoLauncher_hc8dbrsvw3y60\LocalCache\Roaming\.neko-launcher"
set "BUILD=nightly-2026-12-20-c666da0-neko4"
set "INSTANCE=%NEKO%\instances\my-instance"
set "HORIZON_HOME=%INSTANCE%"
set "CTL=%NEKO%\horizon\builds\%BUILD%\horizon-ctl.exe"

"%CTL%" launch --resources "%NEKO%\horizon\prepared\%BUILD%" --game-dir "%INSTANCE%" --world Test --seed 1 --creative --wait
"%CTL%" ui
"%CTL%" click-at 213 120
"%CTL%" screenshot "%CD%\shot.png"
"%CTL%" logs
"%CTL%" quit
```

| | |
|---|---|
| `HORIZON_HOME` | Where logs and crash reports go: the instance |
| `--game-dir` | Where `horizon-mods/` is read from. It defaults to the **working directory**, so without it your mod is not loaded |
| `launch` | The game is its child and keeps its output pipe open. A script that captures the output waits until the window closes, so write it to a file |
| `--socket` | Another path for each game, when several run at once |
| Replies | One line of JSON. The exit status is 0 on success, 1 for an error of the game's, 3 when no game answers |

> ### ⚠ GUI pixels and screen pixels
>
> `click-at`, `drag-at`, `scroll-at` and the boxes `ui` prints are in **GUI pixels**. A `screenshot` is in **screen
> pixels**. At GUI scale 2 a button at 400, 200 in the picture is clicked with `click-at 200 100`. Divide by the scale.

`horizon-ctl ui` lists the game's own widgets. A UI of LDLib2 is drawn by the mod, so its elements are not in that list:
find them in a test, or aim at a place.

[`tools/e2e.py`](../tools/e2e.py) is this loop for `mod-ldlib2` (`deploy`, `launch`, `ctl`, `shot`, `log`, `quit`).

## Check before you share

```bat
cargo test -p ldlib2
cargo horizon-mod check
cargo horizon-mod check target\horizon-mod\ldlib2.hmod
cargo horizon-mod fits
```

`check` without a file needs `rustup target add wasm32-unknown-unknown`.

## When it does not work

| What you see | Why |
|---|---|
| `error: no such command: horizon-mod` | The tool is not on `PATH` |
| *to use `uuid` on `wasm32-unknown-unknown`, specify a source of randomness* | The `js` feature of `uuid` is gone |
| *wasm mod … refused: … imports … `__wbindgen_…`* | JavaScript imports. The `[patch.crates-io]` is missing in the top `Cargo.toml` |
| `run` says code mods run through the launcher | `run` is for content mods. Install the `.hmod` |
| The mod is not in Options > Mods | It is not in the `horizon-mods/` of `--game-dir` |
| It is there, and off | The line in `horizon-mods.txt` is missing |
| It worked, and after some call nothing of it does | A panic in a wasm disables the mod, and the log names it. Look for [`Instant::now`](horizon-mod.md#what-a-wasm-mod-cannot-do) first |
| A UI is there without colours | No stylesheet: the theme is not in your `assets/`, or `stylesheet_files` is empty |
| A UI has boxes and no pictures | The painter draws no images yet: see [what Horizon can draw](horizon-mod.md#what-horizon-can-draw) |
