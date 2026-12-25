# LDLib2 for Horizon

A Rust port of [LDLib2](https://github.com/Low-Drag-MC/LDLib2) 2.2.52 (Low Drag MC; NeoForge, Minecraft 1.21.1) for
mods that run on [Horizon](https://playhorizon.dev/docs/make-a-mod). It has UI with layout and stylesheets, synced and
saved data, an inspector, node graphs and the in-game editor.

These pages are for someone who writes a Horizon mod in Rust and has read, or will read, the
[Java docs](https://low-drag-mc.github.io/LowDragMC-Doc/en/ldlib2/). They say what survived, what changed, and how to
do the same thing here.

![The panel of the mod, over the game](images/panel-hud.png)
<!-- panel-hud.png: a Horizon world with mod-ldlib2's panel drawn in a corner of the HUD -->

## Two crates

| Crate | What it is | Knows the game |
|---|---|---|
| [`ldlib2`](../crates/ldlib2/src/lib.rs) | The library. Everything in these pages is in it. `cargo test` covers it without a game | no |
| [`mod-ldlib2`](../crates/ldlib2-mod/src/lib.rs) | The seam: a Horizon mod that gives the library a clock, a font, input and something to draw with | yes |

**Your mod depends on `ldlib2`, the library.** `mod-ldlib2` offers no API to other mods yet, so a mod that shows a UI
today brings a seam of its own. [horizon-mod.md](horizon-mod.md) has one to start from.

## Read in this order

| Page | For |
|---|---|
| 1. [getting-started.md](getting-started.md) | Toolchain, a first UI with a test, the manifest, the `.hmod`, running it |
| 2. [horizon-mod.md](horizon-mod.md) | The seam: `ClientHost`, `ServerHost`, `Platform`, `Hooks`, every call you owe, and what a wasm mod cannot do |
| 3. [java-to-rust.md](java-to-rust.md) | Every Java package and its Rust home, with the common idioms side by side |
| [ui.md](ui.md) | Elements, events, layout, LSS, textures, XML, screens, HUDs, menus |
| [syncdata.md](syncdata.md) | Synced and saved fields, RPC |
| [configurable.md](configurable.md) | The inspector, and rows for your own types |
| [editor.md](editor.md) | The editor: projects, views, windows, resources |
| [nodegraph.md](nodegraph.md) | Graphs, nodes, ports, the canvas |
| [uitest.md](uitest.md) | Testing a UI with clicks and keys, without a game |
| [utils.md](utils.md) | Math, colours, assets, XML, registries, search, history, async, items and fluids |

Beyond these, the `//!` header of each module is its reference: which Java classes it is, what was dropped, and every
deviation. `cargo doc -p ldlib2 --open` shows them.

## What the Java docs assume and this does not have

| In the Java docs | Here |
|---|---|
| **Kotlin**: `*.dsl.kt`, `TrackData`, property delegates | Nothing. There is one language. Setters return `&Self` and chain, and what is declared rather than coded is [XML](ui.md#a-ui-from-xml) |
| **Compose**: `ldlib2_compose`, a separate optional mod | Not ported, and nothing takes its name. State shown by a widget is [`bind_source`](../crates/ldlib2/src/gui/ui/elements/mod.rs) on a client and [`DataBindingBuilder`](../crates/ldlib2/src/gui/sync/binding_impl.rs) between two sides. A lazy list is [`ScrollerView`](../crates/ldlib2/src/gui/ui/elements/scroll.rs) in its virtual form. Animation is the LSS `transition` property |
| **JEI, REI, EMI** ("XEI") | Not ported: they are mods for the JVM. A viewer would need [`ItemSlot::lookup`](../crates/ldlib2/src/gui/ui/elements/stacks.rs) and `Bindable::set_value`, and both are there. [`core.rs`](../crates/ldlib2/src/core.rs) has the reasons |
| **KubeJS** | Not ported. There is no script, and without reflection every method would have to be declared to one |
| **The 1.21 → 26.1 migration page** | Does not apply. It is about Minecraft versions of the Java mod. This is a port of 2.2.52, and Horizon is Minecraft 26.3 |
| **Annotations**: `@DescSynced`, `@Configurable`, `@LDLRegister`, `@RPCPacket` … | Rust has no reflection, so fields and registrations are declared: see [java-to-rust.md](java-to-rust.md#annotations) |
| **Mixins** | None. The host calls the library, and nothing is patched |
| **Maven, Gradle, the IDEA plugin** | Cargo. The plugin checked annotations, and the compiler checks what replaced them |

## Where each page of the original site went

`—` means there is no Rust equivalent, and why.

### Top level

| Original page | Here |
|---|---|
| Introduction | this page |
| Java Integration | [getting-started.md](getting-started.md). `ILDLibPlugin.onLoad` is the line after `Client::new` or `Server::new` |
| Migration 1.21 → 26.1.x | — Minecraft versions of the Java mod |

### UI

| Original page | Here |
|---|---|
| `getting_start` | [getting-started.md](getting-started.md#a-first-ui), then [ui.md](ui.md) |
| `preliminary/modularui` | [ui.md](ui.md). Look elements up with `ModularUI::find` (an id) and `ModularUI::select` (a selector). There are no lookups by regex or part of an id: filter `ModularUI::elements` |
| `preliminary/layout` | [ui.md](ui.md#layout) |
| `preliminary/event` | [ui.md](ui.md#events) |
| `preliminary/stylesheet` | [ui.md](ui.md#stylesheets-lss) |
| `preliminary/style_animation` | [ui.md](ui.md#animation) |
| `preliminary/data_bindings` | [ui.md](ui.md#values-between-two-sides), and [java-to-rust.md](java-to-rust.md#a-value-on-both-sides) |
| `preliminary/screen_and_menu`, `factory` | [ui.md](ui.md#menus-server-and-client), and [horizon-mod.md](horizon-mod.md#menus). Adding a UI to a menu of the game's own is the host's work: no mixin puts an interface on every menu |
| `xml` | [ui.md](ui.md#a-ui-from-xml) |
| `editor` | [editor.md](editor.md#the-ui-editor) |
| `kotlin_support`, `compose/*` (6 pages) | — see above |
| `kjs_support`, `xei_support` | — see above |
| `hud` | [ui.md](ui.md#screens-huds-and-windows): `Client::huds` |
| `testing/running` | [uitest.md](uitest.md), run by plain `cargo test`. There is no game window, so there is no headless flag, no early window and no focus to manage |
| `testing/multi-process` | [`uitest::wire`](../crates/ldlib2/src/uitest/wire.rs): the sides are roles in one process, and bytes go between them |
| `agent_guide` | — a decision tree over Java, Kotlin and KubeJS. Here there are two answers, XML or Rust |
| `fonts` | [`client::font`](../crates/ldlib2/src/client/font/mod.rs) and [`client::config`](../crates/ldlib2/src/client/config.rs), with the same four modes. A host has to open the font files: see [horizon-mod.md](horizon-mod.md#fonthost) |
| `modular-ui-window` | [`client::window`](../crates/ldlib2/src/client/window.rs). A host has to open the window. The mod API of the pinned Horizon has no call for one that we found |
| `components/*` (32 pages) | [ui.md](ui.md#elements), and the class table in [`elements/mod.rs`](../crates/ldlib2/src/gui/ui/elements/mod.rs). All 32 are there |
| `textures/*` (14 pages) | [ui.md](ui.md#textures), and [`gui/texture.rs`](../crates/ldlib2/src/gui/texture.rs) |

### Editor, node graph, configurable, sync

| Original pages | Here |
|---|---|
| Editor (all) | [editor.md](editor.md). `misc/source-examples` points at Java sources. Here they are [`tests/editor`](../crates/ldlib2/tests/editor/main.rs) |
| Node Graph (all) | [nodegraph.md](nodegraph.md) |
| Configurable (all) | [configurable.md](configurable.md) |
| Sync: `annotations`, `types_support`, `PersistedParser`, `blockentity` | [syncdata.md](syncdata.md) |
| Sync: `rpc_packet` | [java-to-rust.md](java-to-rust.md#a-packet-anybody-can-send), and [`networking.rs`](../crates/ldlib2/src/networking.rs) |

## How to read an example

Every Rust example in this page's three companions (getting-started, horizon-mod, java-to-rust) was compiled against
this repository, and those with a `#[test]` were run. The seam was also compiled against the pinned Horizon SDK, for the
desktop and for `wasm32-unknown-unknown`. What was not checked says `unverified`.
