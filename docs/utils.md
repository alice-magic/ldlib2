# Utilities

What the rest of the library stands on, and what a mod may use by itself. Java: `math`, `utils`, `registry`, `misc`,
`async`. Rust: [`math`](../crates/ldlib2/src/math/mod.rs), [`utils`](../crates/ldlib2/src/utils/mod.rs),
[`registry.rs`](../crates/ldlib2/src/registry.rs), [`misc.rs`](../crates/ldlib2/src/misc.rs),
[`async.rs`](../crates/ldlib2/src/async.rs).

Four substitutions run through all of it:

| Java | Rust |
|---|---|
| joml `Vector3f`, `Matrix4f`, `Quaternionf` | [`glam`](https://docs.rs/glam) `Vec3`, `Mat4`, `Quat`. Use version 0.30 |
| `Codec`, `StreamCodec`, `INBTSerializable`, `CompoundTag` | `serde`, and `serde_json::Value` as the one form of data |
| `LDLib2.RANDOM` | `&mut Rng`, an argument |
| A static map or singleton | a value you hold |

- [Math](#math) · [Colour](#colour) · [Random numbers](#random-numbers) · [Assets](#assets) · [XML](#xml) · [Data and codecs](#data-and-codecs)
- [Identity](#identity) · [Registry](#registry) · [Search](#search) · [History](#history) · [Async](#async) · [Items and fluids](#items-and-fluids)
- [Blocks without a world](#blocks-without-a-world) · [The rest](#the-rest) · [What is not here](#what-is-not-here)

## Math

| Rust | What | Mind |
|---|---|---|
| `Position`, `Size`, `PositionedRect` | Whole pixels | |
| `Rect` | Four edges: `left`, `up`, `right`, `down` | ⚠ below |
| `Range` | Two bounds in either order, that keep `5` a `5` | |
| `Eases`, `Interpolator` | 24 named easings, and a timer for one | |
| `CubicBezierCurve2`, `CubicBezierCurve3`, `ExplicitCubicBezierCurve2` | Curves. The last is a function of x | `get_points(1)` gives what there is; Java throws |
| `GradientColor` | Alpha keys and colour keys at places of their own | |
| `HDRColor` | A colour and an intensity | `to_vec4` has the intensity multiplied in already. Store the `HDRColor`, not the vector |
| `PerlinNoise` | Java's, to the digit | The seed *moves* the field, and does not reshuffle it |
| `Ray` | A segment, for picking | An "infinite" one is 100 long |
| `Transform` | Position, rotation and scale in a hierarchy | Parents are held weakly: keep the root |

> ⚠ **`Rect`'s derived shapes swap two edges, on purpose.** `expand`, `horizontal_expand`, `vertical_expand`, `with_left`,
> `move_horizontal` and their like repeat a mistake in the order of arguments that Java has. `of_absolute`, `of_relative`,
> `is_collide`, `unions` and `intersects` are right. Work out new rects from `left`, `up`, `right` and `down` yourself.

```rust
use glam::Vec3;
use ldlib2::math::{Eases, IEase, ITransform, Rect, Transform};

assert_eq!(Eases::QUAD_IN.interpolate(0.5), 0.25);

let rect = Rect::of_absolute(0, 0, 10, 4);
let grown = rect.expand(1);
assert_ne!(grown, Rect::of_absolute(-1, -1, 11, 5), "what one would expect");

let (arm, hand) = (Transform::new(), Transform::new());
arm.borrow_mut().set_position(Vec3::new(1.0, 0.0, 0.0));
Transform::set_parent(&hand, Some(&arm), false);
hand.borrow_mut().set_local_position(Vec3::new(0.0, 2.0, 0.0));
assert_eq!(hand.borrow().position(), Vec3::new(1.0, 2.0, 0.0));
```

## Colour

`ColorUtils` ([`utils/color.rs`](../crates/ldlib2/src/utils/color.rs)). A colour is an `i32`, ARGB, as in Java: `-1` is
opaque white. In Rust a literal needs a cast: `0xff20_2020_u32 as i32`.

| | |
|---|---|
| Take apart | `alpha`, `red`, … from 0 to 1; `alpha_i`, `red_i`, … from 0 to 255 |
| Put together | `color(a, r, g, b)`, `color_f`, `from_vec4` (r, g, b, a) |
| Mix | `blend_rgb_color`, `blend_oklab_color` (which styles use), `soft_light_blend`, `average_color` |
| Other spaces | `hsb_to_rgb`, `rgb_to_hsb`, OKLAB, HSL |
| Read | `parse_color`: `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb()`, `rgba()` |

```rust
use ldlib2::utils::ColorUtils;

assert_eq!(ColorUtils::parse_color("#ff0000"), Some(0xffff_0000_u32 as i32));
assert_eq!(ColorUtils::green_i(0xff20_8040_u32 as i32), 0x80);
```

## Random numbers

`Rng` ([`utils/rng.rs`](../crates/ldlib2/src/utils/rng.rs)): `from_seed`, `next_f32`, `next_i32_below`, `next_gaussian`.
The same seed gives the same numbers, which are **not** those of `java.util.Random`. Not for secrets.

## Assets

[`utils/assets.rs`](../crates/ldlib2/src/utils/assets.rs). A namespace has a folder that is written to, and under it the
layers of mods and resource packs, which are only read. The topmost that has a file wins.

| Rust | Java | |
|---|---|---|
| `AssetFiles` | `AssetFiles`, `ResourceHelper` | Reads through all layers: `find`, `locate`, `list`, `is_packed`, `source_of` |
| `AssetMounts` | same | Which folder is a namespace's own: `mount`, and else `<game>/ldlib2/assets/<namespace>` |
| `PackAssets` | same | The read-only layers, topmost first |

```rust
use std::fs;

use ldlib2::utils::assets::{AssetFiles, AssetLayer, AssetMounts, PackAssets};
use ldlib2::utils::files::FileUtility;
use serde_json::{json, Value};

let game = std::env::temp_dir().join(format!("ldlib2-docs-{}", std::process::id()));
let pack = game.join("a_pack").join("assets");
fs::create_dir_all(pack.join("mymod/data")).unwrap();
fs::write(pack.join("mymod/data/a.json"), r#"{"from": "pack"}"#).unwrap();

let files = AssetFiles {
    mounts: AssetMounts::new(&game),
    packs: PackAssets::new([AssetLayer { root: pack, source: "A pack".into() }]),
};
let read = || -> Value {
    FileUtility::load_json(&files.find("mymod", "data/a.json").unwrap()).unwrap()
};
assert_eq!(read(), json!({ "from": "pack" }));

// The namespace's own file goes on top.
let own = files.mounts.directory_of("mymod").unwrap().join("data/a.json");
FileUtility::save_json(&own, &json!({ "from": "me" })).unwrap();
assert_eq!(read(), json!({ "from": "me" }));
fs::remove_dir_all(&game).unwrap();
```

- **Files inside a jar or zip are not read.** Unpack the `assets` folder and pass that.
- The layers are listed when `PackAssets` is made. When packs change, make a new one.
- A path that climbs out of its namespace is refused, and a link is not followed when listing.
- `FileUtility` gives `io::Error`s where Java gives null. JSON is strict: no comments.

## XML

[`utils/xml.rs`](../crates/ldlib2/src/utils/xml.rs). A small parser for UI files, and typed attributes.

```rust
use ldlib2::utils::xml::Element;

let xml = Element::parse(r##"<slot item="stone" count="3" color="#ff0000" at="1 2 3"/>"##).unwrap();
let stack = xml.item_stack(|_tag| None).unwrap();
assert_eq!((stack.id.as_str(), stack.count), ("minecraft:stone", 3));
assert!(xml.get_as_block_pos("at").is_some() && xml.get_as_color("color").is_some());
assert_eq!(xml.get_as::<i32>("missing").unwrap_or(7), 7);
```

No DTD (a file with a `<!DOCTYPE` is refused), at most 512 elements deep, and text only: decode the bytes first. **An id is
not looked up.** An item that does not exist comes back all the same.

## Data and codecs

| Rust | For | Java |
|---|---|---|
| [`utils::data`](../crates/ldlib2/src/utils/data.rs): `BlockPos`, `Direction`, `BlockState`, `ItemStack`, `BlockInfo`, `EntityInfo`, `CompoundTag` | The game's things as plain values, in the shape of Mojang's codecs | the classes themselves |
| [`utils::codecs`](../crates/ldlib2/src/utils/codecs.rs): `compat`, `enum_or`, `char_code` | Reading older formats, and unknown enum names | `LDLibExtraCodecs` |
| [`utils::tag`](../crates/ldlib2/src/utils/tag.rs): `TagBuilder`, `TagUtils` | Building, dotted paths, differences | same |
| [`utils::number`](../crates/ldlib2/src/utils/number.rs): `Number` | A number that keeps its width | `NUMBER` |
| [`syncdata::wire`](../crates/ldlib2/src/syncdata/wire.rs): `Writer`, `Reader` | A `Value` as bytes | `ByteBufUtil` |
| [`utils::persisted_parser`](../crates/ldlib2/src/utils/persisted_parser.rs) | Saving declared fields: [syncdata.md](syncdata.md#saving-persistedparser) | `PersistedParser` |

```rust
use ldlib2::syncdata::{Reader, Writer};
use ldlib2::utils::tag::{TagBuilder, TagUtils};
use serde_json::{json, Value};

let mut tag = TagBuilder::compound().add("level", 3).add("owner", None::<String>).build();
assert!(!tag.contains_key("owner"), "a `None` is left out, and not written as null");
TagUtils::set_tag_extended(&mut tag, "stats.speed", json!(2));
assert_eq!(TagUtils::get_tag_extended(&tag, "stats.speed"), Some(&json!(2)));

let mut writer = Writer::new();
writer.write_value(&Value::Object(tag.clone()));
let mut reader = Reader::new(writer.as_bytes());
assert_eq!(reader.read_value(), Value::Object(tag));
// A reader does not fail as it goes. Ask at the end.
assert!(!reader.has_failed() && reader.remaining() == 0);
```

## Identity

| Rust | |
|---|---|
| `IdentityMap<T>` ([`utils/identity.rs`](../crates/ldlib2/src/utils/identity.rs)) | Small numbers for values, so that a packet can name one. **By `Eq`, not by identity**, whatever the name says |
| `uuid::Uuid` | `Uuid::new_v4()`. In `wasm32-unknown-unknown` the `uuid` crate needs its `js` feature |

## Registry

`LDLRegistry<V>` ([`registry.rs`](../crates/ldlib2/src/registry.rs)): values by name, the highest priority first. Nothing
scans for `@LDLRegister`. You register, with an `LDLRegister` that says what the annotation did.

```rust
use ldlib2::registry::{LDLRegister, LDLRegistry};

let mut shapes = LDLRegistry::new("mymod:shapes");
shapes.register(LDLRegister::new("square"), 4).unwrap();
shapes.register(LDLRegister { priority: 10, ..LDLRegister::new("triangle") }, 3).unwrap();
assert!(shapes.register(LDLRegister::new("square"), 5).is_err(), "taken");
assert_eq!(shapes.get("square"), Some(&4));
assert_eq!(shapes.iter().next().unwrap().1, &3);
```

`auto_register(platform, register, value)` also looks at `environment` and at which mod it is for. What became of each
registry in `LDLib2Registries` is a table in the header of [`core.rs`](../crates/ldlib2/src/core.rs).

## Search

`SearchEngine<T>` ([`utils/search.rs`](../crates/ldlib2/src/utils/search.rs)) searches on a thread, and a new word
overtakes the last one.

```rust
use std::sync::mpsc;

use ldlib2::utils::search::{ResultSink, SearchEngine};

let (send, found) = mpsc::channel();
let names = ["stone", "sand", "sandstone"];
let mut engine = SearchEngine::new(
    move |word: &str, results: &ResultSink<'_, &'static str>| {
        for name in names {
            // False once another word was searched for: stop.
            if name.contains(word) && !results.accept(name) {
                return;
            }
        }
    },
    // On the thread of the search, so hand it over.
    move |name| drop(send.send(name)),
);
engine.search_word("sand").unwrap();
assert_eq!([found.recv(), found.recv()], [Ok("sand"), Ok("sandstone")]);
```

## History

`HistoryStack<T>` ([`utils/history.rs`](../crates/ldlib2/src/utils/history.rs)): undo over whole states. The size counts
the current state too.

```rust
use ldlib2::utils::history::HistoryStack;

let mut history = HistoryStack::new(20).expect("not of size zero");
for state in ["", "a", "ab"] {
    history.record(state);
}
assert!(history.undo());
assert_eq!(history.current(), Some(&"a"));
assert!(history.redo() && !history.can_redo());
```

## Async

[`async.rs`](../crates/ldlib2/src/async.rs), the module `ldlib2::r#async`. An `AsyncLogic` is called once a tick on a thread
beside the server's. What it finds out goes into a `PeriodTask`, which runs on the server's thread in a later tick.

| Java | Rust |
|---|---|
| `AsyncThreadData.getOrCreate(level)` | `server.level("minecraft:overworld")` |
| `addAsyncLogic`, `removeAsyncLogic` | `add(Arc<dyn AsyncLogic>)`, `remove(&logic)` |
| `AsyncThreadData.periodTask(..)`, a `ThreadLocal` | `period.task::<T>()`, on the `Period` the logic is given |

**Nothing that syncs itself can go here.** Managed objects are `Rc`s, and a logic has to be `Send + Sync`: the compiler
says so. Java uses this thread for just that.

## Items and fluids

[`misc.rs`](../crates/ldlib2/src/misc.rs). NeoForge's `IItemHandlerModifiable` and `IFluidHandler` are the traits
`ItemHandler` and `FluidHandler`. No stack is `None`.

| Rust | Java |
|---|---|
| `ItemStackTransfer` | `ItemStackTransfer`, `ItemStackHandler` |
| `FluidStorage` | `FluidStorage`, `FluidTank` |
| `ItemTransferList`, `FluidTransferList` | same |
| `Cycle<S>`, `Choice<S>` | `CycleItemStackHandler`, `TagOrCycle…Transfer` and the others |

```rust
use ldlib2::misc::{FluidHandler, FluidStorage, ItemHandler, ItemStackTransfer, Stack};
use ldlib2::utils::data::ItemStack;
use ldlib2::utils::xml::FluidStack;

let chest = ItemStackTransfer::new(2).with_filter(|stack| stack.id != "minecraft:dirt");
assert_eq!(chest.insert(0, ItemStack::of("minecraft:stone", 10), false), None, "all of it fits");
assert!(chest.insert(0, ItemStack::of("minecraft:dirt", 1), false).is_some(), "it comes back");
assert_eq!(chest.stack(0).map(|stack| stack.count), Some(10));

let tank = FluidStorage::new(1000);
assert_eq!(tank.fill(&FluidStack::new("minecraft:water", 1500), false), 1000);
```

The library does not know that a sword does not stack: `with_stack_size(|stack| ..)`. Changes are heard with
`ContentChangeAware::set_on_contents_changed`.

## Blocks without a world

| Rust | Java |
|---|---|
| [`VirtualLevel`](../crates/ldlib2/src/utils/virtual_level.rs) | `TrackedDummyWorld`. For a [`Scene`](ui.md#elements). Nothing ticks in it |
| [`RayTraceHelper`](../crates/ldlib2/src/utils/ray.rs) | same. You say which cells stop it. At most 201 cells |
| [`Aabb`, `ShapeUtils`, `Builder3D`](../crates/ldlib2/src/utils/shape.rs) | `AABB`, `ShapeUtils`, `Builder3D`. A shape is a list of boxes, and rotating does not merge them |

## The rest

| Rust | |
|---|---|
| [`utils::animation`](../crates/ldlib2/src/utils/animation.rs) | `KeyFrames`, `AnimationEngine`: what styles are animated with. See [ui.md](ui.md#animation) |
| [`utils::text`](../crates/ldlib2/src/utils/text.rs) | `Localization`: translations by key. `append` is how the game's language gets in |
| [`utils::scope`](../crates/ldlib2/src/utils/scope.rs) | `Scope`: runs a closure when dropped |
| [`utils::types`](../crates/ldlib2/src/utils/types.rs) | `TypeUtils::is_assignable_from`, for [node graphs](nodegraph.md#types) |
| [`gui::ui::util`](../crates/ldlib2/src/gui/ui/util.rs) | `TreeNode`, `TreeBuilder`, `MenuBuilder`, `TextFormattingUtil`, `WindowDragHelper` |
| [`core`](../crates/ldlib2/src/core.rs) | `Server`: commands, packets and async for the server's half. `Platform` |

## What is not here

| Java | Why |
|---|---|
| `Consumer4`…`Consumer16` | closures: [`utils/consumer.rs`](../crates/ldlib2/src/utils/consumer.rs) |
| `ReflectionUtils`, most of `TypeUtils` | no reflection |
| NBT files | no reader for them. `CompoundTag` is a JSON object, whose numbers have no width |
| Registry lookups in `XmlUtils`, `ITEM_STACK`, `RecipeHolder` | the caller has the game |
| `FluidHelper`, all but two constants | NeoForge's `FluidType` |
| `PlayerInventoryTransfer`, `LocalSlot` | the host's `ItemHandler`; an unbound `ItemSlot` |
| `core.mixins`, `plugin`, `integration` | each is accounted for in [`core.rs`](../crates/ldlib2/src/core.rs) |
