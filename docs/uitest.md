# Testing a UI

Java: `com.lowdragmc.lowdraglib2.uitest`. Rust: [`crates/ldlib2/src/uitest`](../crates/ldlib2/src/uitest/mod.rs).

Drives a UI with a mouse and a keyboard, and checks what became of it. It runs in `cargo test`, without a game, a window
or a graphics card, on a clock of its own: a scenario that waits a second takes a few milliseconds.

- [A scenario](#a-scenario) · [Setup](#the-stage-and-the-game) · [Targets](#targets) · [Gestures](#gestures) · [Waiting](#waiting) · [Checks](#checks)
- [Several sides](#several-sides) · [Options](#options) · [Running from outside](#running-from-outside) · [Reports](#reports) · [Recording](#recording) · [What is not here](#what-is-not-here)

## A scenario

```rust
use ldlib2::uitest::{run, RunConfig, Scenario};

let greeting = Scenario::new("greeting", "example", |t| {
    let ui = t.stage.load(
        r#"<ui><root style="width: 200; height: 60">
            <text-field id="name"/>
            <toggle id="loud" text="loud"/>
        </root></ui>"#,
    )?;
    t.open("greeting", ui)?;

    t.click("#name")?;
    t.type_text("world")?;
    // The middle of a toggle is its label, and only the box can be clicked.
    t.click("#loud .__toggle_button__")?;

    t.check_value("#name", "world");
    t.check_value("#loud", true);
    Ok(())
});
let report = run(&RunConfig::default(), &[greeting]);
assert!(report.is_pass(), "{}", report.summary());
```

In Java a scenario *describes* steps to a `ScenarioBuilder`, because Minecraft owns the loop. Here it is a function and the
harness owns the loop. A step is done when its call returns, so a result is a `let`, repeating is a `for`, and a condition
an `if`.

| Outcome | How |
|---|---|
| A step that cannot be done | returns a `Failure`. `?` ends the scenario |
| A check that does not hold | is noted, and the scenario **goes on** |
| `t.require("why", holds)?` | a check that ends it |
| `assert!` | works, and says less |

**Look at `report.is_pass()`.** A run never panics for a failed scenario.

## The stage and the game

`t.stage` has what elements are made with, and `t.game` is a `HarnessGame`: every character is 6 wide, the clipboard is its
own, and there are no translations.

| | |
|---|---|
| `t.stage.load(xml)?` | A `UI` from XML |
| `t.stage.tools` | The `Toolkit`, for elements made in code |
| `t.stage.elements` | The registry: add your own widgets before `load` |
| `t.stage.sheets` | The `StylesheetManager`. **No theme is loaded** |
| `t.stage.read_with(..)` | How to read the value of a widget of your own, for `check_value` |
| `t.stage.text(&element)`, `value(&element)` | What it says and has |
| `t.game.clipboard`, `t.game.sounds`, `t.game.language` | To look at, or to set |

The screen is 960 by 540: `RunConfig::window` of 1920 by 1080, at a `gui_scale` of 2.

## Targets

Anything with a `target` takes one of three:

| Target | |
|---|---|
| `"#id"`, `".class"`, `"dialog button"` | A selector, as in [LSS](ui.md#stylesheets-lss). **It has to match exactly one element** |
| `&element` | A `UIElement` |
| `Vec2` | A point of the UI |

To narrow down: `t.query("button")?.with_text("OK").one()?`, `.nth(1)`, `.of::<Toggle>()`, `.filter("why", |e| ..)`,
`.exclude_internal()`, `.list()`. The caption of a button is not its own text for `with_text`: that finds the text element
in it.

Gestures aim at the middle of an element. One that is covered, off the screen or without a size is a `Failure`. A `Vec2`
is not checked: whatever is there gets it.

## Gestures

| | |
|---|---|
| Mouse | `hover`, `click`, `right_click`, `middle_click`, `shift_click`, `double_click`, `scroll(target, notches)`, `drag(from, to)`, `drop_files(target, paths)` |
| Keyboard | `key(code, modifiers)`, `key_down(code)`, `key_up(code)`, `type_text(text)`, `type_into(selector, text)` |
| Focus | `focus(selector)`, `blur()` |

- `scroll` goes **up** for a positive number.
- Keys are GLFW's numbers. Letters are their upper case: `'A' as i32`.
- `type_into` replaces what is there.
- `deliver(InputEvent)` does one raw thing, and lets no frame pass.

## Waiting

After each gesture the harness lets 60 ms pass (`settle_ms`). For anything longer, wait for the thing itself:

| | |
|---|---|
| `wait_until("what", \|t\| ..)` | Until it is true |
| `wait_for(selector)`, `wait_for_text`, `wait_for_text_containing` | |
| `wait_ms`, `wait_ticks`, `frames` | A fixed time |
| `wait("what", \|t\| Err(..))` | Until it is `Ok`. What it said last is in the report |

These give up after `timeout_ms` (5000), of harness time. **A thread has a clock of its own**: a
`SearchEngine` may need real milliseconds while the harness' 5 seconds are over in a few. Raise `timeout_ms` and sleep a
millisecond in the closure, as `wait_for_thread` in [`tests/editor/desk.rs`](../crates/ldlib2/tests/editor/desk.rs) does.

## Checks

| | |
|---|---|
| Any | `check("what", bool)`, `check_equals("what", expected, actual)`, `require` |
| Text, value | `check_text`, `check_text_contains`, `check_value(selector, json)` |
| There | `check_exists`, `check_count(selector, n)`, `check_visible`, `check_hidden` |
| State | `check_focused`, `check_hovered`, `check_class(selector, "__disabled__")` |
| Place | `check_bounds(selector, \|(at, size)\| ..)` |

`t.step("name", |t| ..)` and `t.group("name", |t| ..)` give the report structure. `t.teardown("name", |t| ..)` runs at the
end whatever happened. `t.log(..)` and `t.attach(key, value)` write into the report.

## Several sides

Java's `mp` starts a server and clients as processes. Here they are roles in one scenario, each with a UI and a mouse of
its own, and a wire between them. A message takes at least a tick, so nothing is there at once.

```rust
use std::cell::Cell;
use std::rc::Rc;

use ldlib2::gui::ui::widget::EventKind;
use ldlib2::uitest::{run, RunConfig, Scenario};
use serde_json::json;

let scenario = Scenario::new("lamp", "sync", |t| {
    let (server, client) = t.wire(2); // two ticks each way
    let level = Rc::new(Cell::new(0));

    t.as_role("server", |t| {
        let ui = t.stage.load("<ui><root/></ui>")?;
        let level = Rc::clone(&level);
        let port = server.clone();
        ui.root.on(EventKind::Tick, move |_| {
            while let Some(call) = port.receive() {
                level.set(level.get() + call.as_i64().unwrap_or_default());
            }
        });
        t.open("the world", ui)
    })?;
    t.as_role("client", |t| {
        let ui = t.stage.load(r#"<ui><root><button id="up" text="up"/></root></ui>"#)?;
        let port = client.clone();
        ui.root.find("up").expect("it is in the file").on(EventKind::MouseDown, move |_| {
            port.send(json!(1));
        });
        t.open("the lamp", ui)?;
        t.click("#up")
    })?;
    let there = Rc::clone(&level);
    t.wait_until("the server has heard", move |_| there.get() == 1)
});
let report = run(&RunConfig::default(), &[scenario]);
assert!(report.is_pass(), "{}", report.summary());
```

`wait_for_sync("what", |t| on_the_server, |t| on_the_client)` waits until two values are the same, and says both when they
never are.

## Options

`Scenario::with(ScenarioOptions { .. })`, or `t.options` halfway through.

| Field | Default | |
|---|---|---|
| `settle_ms` | 60 | After each step that may have changed the UI |
| `timeout_ms` | 5000 | For a wait |
| `scenario_timeout_ms` | 120000 | For all of it |
| `on_error` | `AbortScenario` | or `Continue` |
| `capture_on_failure`, `capture_every_step` | true, false | |
| `gui_scale` | the run's | |
| `tags`, `skip_reason` | none | |

## Running from outside

`RunConfig::from_env()` reads the environment, for a binary of tests that lets somebody pick. It is `Ok(None)` without
`LDLIB2_UITEST_RUN`. Java has system properties, `ldlib2.uitest.*`.

| Variable | Value |
|---|---|
| `LDLIB2_UITEST_RUN` | `all`, a name, `group:<g>`, `tag:<t>`, or several with commas |
| `LDLIB2_UITEST_EXCLUDE` | the same |
| `LDLIB2_UITEST_OUT` | The folder for whoever writes the report |
| `LDLIB2_UITEST_WINDOW`, `LDLIB2_UITEST_GUI_SCALE` | `1920x1080`, `2` |
| `LDLIB2_UITEST_SHARD` | `0/4`: one of four machines |
| `LDLIB2_UITEST_WEIGHTS` | The report of an earlier run, to split by time |
| `LDLIB2_UITEST_RECORD_FPS` | Record takes, at so many frames a second |

`mod:` and `regex:` in a selection are errors. There are no threads in the harness: `cargo test` runs tests in parallel
already.

## Reports

```rust
use std::path::Path;

use ldlib2::uitest::RunReport;

/// `report.json` and `report.txt`. A run itself writes nothing.
fn keep(report: &RunReport, folder: &Path) -> std::io::Result<()> {
    println!("{}", report.summary());
    report.write(folder)
}
```

The JSON has Java's names. It has no dates and no measured times, so two runs of the same scenarios give the same report.
`RunReport::merge` puts those of several shards together, and proves that nobody ran a different list.

> **A capture is not a picture.** `t.screenshot("label")` keeps a list of the visible elements, with their places, values
> and states. Two captures can be compared, and colours and textures are not in them. For pixels, draw in `run_shown`,
> which hands every frame to a host.

## Recording

`t.take(name, TakeOptions { .. }, |t| ..)` records what is done in it, when the run has `record_fps`, and otherwise only
does it. A `Recording` is every input with its frame, and the captions, camera and clicks. `t.replay(&recording)` does it
again. In a take: `caption(language, text)`, `spotlight(Some(&element))`, `zoom(area, ms)`, `zoom_out(ms)`, `hold(ms)`.

**There is no video.** Reading pixels back and encoding them needs a device. A host draws the frames in `run_shown`, with
the `Overlay` on top (pointer, clicks, keys, caption).

![An overlay on a recorded frame](docs/images/uitest-overlay.png)
<!-- uitest-overlay.png: one frame of a take drawn by a host: pointer with a click ripple, key display "Ctrl + Z", a caption -->

## What is not here

| Java | Instead |
|---|---|
| `ScenarioBuilder`, `UITestRunner` | functions |
| Finding scenarios by an annotation | a list you hand to `run` |
| `InputMode.REAL`, a window, focus, headless runs | there is no window |
| A world, blocks, players, `ServerContext` | whatever the scenario has for them |
| `checkScreen`, `awaitScreen` | `t.open` returns when it is open |
| `FieldAccess`, private fields by name | keep a handle to what you made |
| `ParallelTestOrchestrator`, `ChildBuilds`, the watchdog | `cargo test` |
| ffmpeg, mp4 | the host |

What it cannot find, because nothing is drawn: a wrong shader, state left behind by somebody else's draw, and text that is
blurred. The longer list is in [`tests/ui/main.rs`](../crates/ldlib2/tests/ui/main.rs).

The other suites are the best examples: [`tests/ui`](../crates/ldlib2/tests/ui),
[`tests/editor`](../crates/ldlib2/tests/editor),
[`tests/nodegraphtookit_edit`](../crates/ldlib2/tests/nodegraphtookit_edit).
