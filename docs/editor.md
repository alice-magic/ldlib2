# The in-game editor

Java: `com.lowdragmc.lowdraglib2.editor`. Rust: [`crates/ldlib2/src/editor`](../crates/ldlib2/src/editor/mod.rs).

A bar with menus, a dock of views, a project that is opened and saved, resources, an asset browser, a keymap and
settings. In Java you extend `Editor`. Here `Editor` is a widget, and what a subclass would change is an option or is
added to it.

![The editor](docs/images/editor.png)
<!-- editor.png: the editor with a project open: a view in the centre, inspector right, resource strip at the bottom -->

- [An editor](#an-editor) · [Projects](#projects) · [Views and the dock](#views-and-the-dock) · [Windows](#windows)
- [Menus](#menus) · [Keymap](#keymap) · [Settings](#settings) · [Inspector and history](#inspector-and-history)
- [Resources](#resources) · [Asset browser](#asset-browser) · [Scene editor](#scene-editor) · [The UI editor](#the-ui-editor)
- [Files it writes](#files-it-writes) · [What is not here](#what-is-not-here)

| Overridden in Java | Here |
|---|---|
| `createNewEditorInstance` | the closure an `EditorWindow` is made with |
| `initMenus`, `addProjectProvider` | `Editor::add_menu`, `EditorOptions::project_types` |
| `initEditorSettings` | `editor.settings.register(..)` |
| `initKeymap` | `editor.keymap.register(..)` |
| `onPrepare…View`, splits in the constructor | `Editor::add_view`, `EditorOptions::layout` |
| `IProject.onLoad(editor)`, `onClosed(editor)` | `Editor::on_project` |

## An editor

```rust
use std::path::Path;
use std::rc::Rc;

use ldlib2::editor::browser::AssetBrowser;
use ldlib2::editor::project::{Project, ProjectType};
use ldlib2::editor::resource::{ResourceKind, ResourceLibrary, Resources};
use ldlib2::editor::ui::dock::{Place, CENTER};
use ldlib2::editor::ui::resource_host::EditorResources;
use ldlib2::editor::ui::shell::{Editor, EditorOptions, ProjectEvent};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::editor::ui::View;
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::elements::{Bindable, Toolkit};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::utils::assets::{AssetFiles, AssetMounts, PackAssets};
use ldlib2::utils::data::CompoundTag;
use serde_json::json;

/// What is edited: `IProject`.
#[derive(Default)]
struct Notes {
    text: Vec<String>,
}

impl Project for Notes {
    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        saved.insert("text".into(), json!(self.text));
        saved
    }

    fn load(&mut self, saved: &CompoundTag) {
        let text = saved.get("text").cloned().unwrap_or_default();
        self.text = serde_json::from_value(text).unwrap_or_default();
    }
}

struct NotesType;

impl ProjectType for NotesType {
    fn name(&self) -> &str {
        "mymod.project.notes" // a translation key
    }

    fn suffix(&self) -> &str {
        ".notes.json"
    }

    fn create(&self) -> Box<dyn Project> {
        Box::new(Notes::default())
    }
}

/// `game` is the game's folder.
fn notes_editor(kit: &Toolkit, game: &Path) -> UIElement {
    let files = Rc::new(AssetFiles { mounts: AssetMounts::new(game), packs: PackAssets::new([]) });
    // Made before the editor, because the browser is part of that and wants it already.
    let host = EditorResources::new(kit);
    let root = game.join("ldlib2").join("assets");
    let browser = AssetBrowser::new(kit, &host.as_host(), &files, Resources::default(), &root);

    let options = EditorOptions {
        project_types: vec![Rc::new(NotesType)],
        browser: Rc::new(kit.element(browser)),
        ..EditorOptions::new("mymod:notes", EditorStore::new(game, &files))
    };
    let element = kit.element(Editor::new(kit, options));
    host.attach(&element);
    let editor = element.widget::<Editor>().expect("just made");

    let page = kit.element(TextArea::new(kit));
    editor.add_view(View::new("mymod.view.text", Texture::default(), &page), Place::new(CENTER));

    let kit = kit.clone();
    editor.on_project(move |editor, open, event| {
        // The editor takes the resources of a closed project away by itself.
        if event != ProjectEvent::Opened {
            return;
        }
        let mut resources = Resources::default();
        resources.add(&ResourceLibrary::new(ResourceKind::colors(), &files));
        resources.add(&ResourceLibrary::new(ResourceKind::textures(), &files));
        host.load(&resources);
        println!("{} is open in {:?}", open.kind.name(), editor.title());
        if let Some(page) = page.widget::<TextArea>() {
            page.set_value(vec!["…".into()], false);
        }
        let _ = &kit;
    });
    element
}

let kit = ldlib2::uitest::Stage::new(()).tools;
let element = notes_editor(&kit, &std::env::temp_dir().join("ldlib2-docs"));
let editor = element.widget::<Editor>().unwrap();
let kind: Rc<dyn ProjectType> = Rc::new(NotesType);
editor.load_project(&kind, kind.new_project(), None);
assert!(editor.project().is_some());
```

Show it: put `element` into a UI (`UI::new(element, Vec::new())`, `client.open_screen`), or into an
[`EditorWindow`](#windows), which is what gives it tabs, minimize and maximize.

> **It looks bare without a theme.** The default stylesheet of the appearance settings is `ldlib2:lss/ore`, which is
> **not in this repository**; only `dusk` is. A sheet that is not there is skipped without a word.

## Projects

[`editor/project.rs`](../crates/ldlib2/src/editor/project.rs).

| `ProjectType` | Default |
|---|---|
| `name`, `suffix`, `create` | required |
| `save_folder`, `default_save_file` | in `ldlib2/assets`; the first of `new`, `new_1`, … that is free |
| `icon`, `icon_of(file)`, `append_file_menu` | for the browser |
| `load`, `save`, `is_dirty`, `to_file` | JSON, `{"meta": {…}, "data": {…}}` |

| `Editor` | |
|---|---|
| `open_project(file)`, `load_project(&kind, project, file)` | Opens one. If one is open already it asks |
| `save_project(then, is_told)`, `save_project_as(then)` | |
| `close_project(then)`, `is_project_dirty()` | Asks to save. **Outside of a UI there is nobody to ask, and the project stays open** |

A project hears `on_open(&keymap)` and `on_close`. It does not get the editor: whoever needs it listens with
`Editor::on_project`. **Project files Java wrote are binary NBT and are not read.**

## Views and the dock

A `View` ([`editor/ui/mod.rs`](../crates/ldlib2/src/editor/ui/mod.rs)) is a struct around an element: `name`, `icon`,
`element`, `title`, `can_close`, `can_float`, `on_close`, `unsaved`. `name` is a translation key and what a saved layout
calls it.

Where the views are is a value, a [`Dock`](../crates/ldlib2/src/editor/ui/dock.rs). Change it with `edit_dock`, and the
elements follow.

| Anchor | Where in the default layout | Holds |
|---|---|---|
| `LEFT` | left | |
| `CENTER` | middle | what is worked on |
| `BOTTOM` | bottom | the resources |
| `RIGHT` | right | the inspector and the history |

```rust
use ldlib2::editor::ui::dock::{Edge, LayoutNode, Place, CENTER, LEFT};
use ldlib2::editor::ui::shell::Editor;
use ldlib2::editor::ui::View;
use ldlib2::gui::ui::elements::keywords::Axis;

/// Before the editor is made: `EditorOptions { layout: two_panes(), .. }`.
fn two_panes() -> LayoutNode {
    LayoutNode::split(Axis::Horizontal, 30.0, LayoutNode::pane(LEFT), LayoutNode::pane(CENTER))
}

/// After: a view in a pane of its own, to the right of what is in the centre.
fn beside_the_centre(editor: &Editor, view: View) {
    let id = editor.add_view(view, Place::new(CENTER));
    editor.edit_dock(|dock| {
        let centre = dock.at(&Place::new(CENTER));
        dock.split(id, centre, Edge::Right)
    });
    editor.bring_to_front(id);
}
```

| | |
|---|---|
| `add_view(view, home)` | At `home`, or where the saved layout has one of its name |
| `remove_view(id)` | Without asking. The user's cross asks when `unsaved` says so |
| `float(id)`, `dock_back(id)` | A window of the system if the host opens one, and else a panel over the editor |
| `layout()`, `apply_layout(&node)` | The splits with names in them, for a file |
| `cycle_view(1)`, `toggle_pane_maximized()` | |

Splits nest 16 deep (`MAX_DEPTH`). Past that a split becomes a tab. `viewFilter` and `immortal` are gone. `unsaved` is
asked when a view is closed, and **not when the editor around it is**, as in Java.

## Windows

[`editor/ui/window.rs`](../crates/ldlib2/src/editor/ui/window.rs). An `EditorWindow` holds editors side by side.
`EditorWindows` knows those of a game by id, and keeps the ones that are minimized.

```rust
use std::rc::Rc;

use ldlib2::editor::ui::shell::Editor;
use ldlib2::editor::ui::window::{EditorHost, EditorWindow, EditorWindows};
use ldlib2::gui::ui::elements::Toolkit;

fn show(
    windows: &Rc<EditorWindows>,
    kit: &Toolkit,
    host: &Rc<dyn EditorHost>,
    make: impl Fn() -> Editor + 'static,
) {
    // The one that was put away, or a new one. `None` when it is in a window of its own already.
    if let Some(window) = windows.show(kit, host, "mymod:notes", make) {
        let own = window.widget::<EditorWindow>();
        assert!(own.is_some_and(|own| !own.editors().is_empty()));
    }
}
```

`EditorHost` is what the game has to bring: `open_window`, `show_screen`, `close_screen`, and `AppearanceHost` for
stylesheets, fonts and the GUI scale. `()` is a host with none of it. Then nothing fails, and nothing is shown by
itself: you put the element into a UI. The same host goes into `EditorOptions::host`.

> No host is implemented in this repository at commit `1f3b349`. Windows of the system, and the GUI scale of the
> editor, work only once `mod-ldlib2` has one.

## Menus

```rust
use std::rc::Rc;

use ldlib2::editor::ui::menu::MenuTab;
use ldlib2::editor::ui::shell::Editor;

fn menus(editor: &Editor) {
    // A word of its own in the bar.
    let tools = Rc::new(MenuTab::new("mymod.menu.tools"));
    tools.on_open(|_, menu| {
        menu.leaf("mymod.menu.count", || println!("counted"));
    });
    editor.add_menu(&tools);

    // An entry in one that is there. The file menu has a branch of that name, and this goes on with it.
    editor.file_menu.on_open(|editor, menu| {
        let has_project = editor.project().is_some();
        menu.branch("ldlib.gui.editor.menu.new", |new| {
            if has_project {
                new.leaf("mymod.menu.page", || println!("a page"));
            }
        });
    });
}
```

A menu is built anew whenever it opens, so ask for state in the closure.

## Keymap

[`editor/keymap/mod.rs`](../crates/ldlib2/src/editor/keymap/mod.rs). A key goes to what has the focus first, and up. The
editor hears of it last, unless `Widget::owns_key` says that the focused element wants it. Of several actions with the
chord, the most specific `KeyContext` is asked first, then the highest `priority`, then the newest. One that returns
`false` passes it on.

| Action (`actions::…`) | Keys | Action | Keys |
|---|---|---|---|
| `SAVE` | Ctrl+S | `CUT` | Ctrl+X |
| `SAVE_AS` | Ctrl+Shift+S | `PASTE` | Ctrl+V |
| `OPEN_PROJECT` | Ctrl+O | `DUPLICATE` | Ctrl+D |
| `SETTINGS` | Ctrl+Alt+S | `SELECT_ALL` | Ctrl+A |
| `CLOSE_EDITOR` | none | `FIND` | Ctrl+F |
| `UNDO` | Ctrl+Z | `NEXT_VIEW` | Ctrl+PageDown, Ctrl+Tab |
| `REDO` | Ctrl+Y, Ctrl+Shift+Z | `PREVIOUS_VIEW` | Ctrl+PageUp, Ctrl+Shift+Tab |
| `COPY` | Ctrl+C | `MAXIMIZE_PANE` | Ctrl+M |
| `MINIMIZE_WINDOW` | Ctrl+Alt+Down | `MAXIMIZE_WINDOW` | Ctrl+Alt+Up |

These are Java's. Copy, undo and the like are sent as UI commands to what has the focus. The editor's own undo runs only
if nothing there claims it.

```rust
use ldlib2::editor::keymap::{
    categories, Bindings, EditorAction, KeyChord, KeyContext, Keymap, KeymapContext,
};

const F5: i32 = 294; // as GLFW numbers keys

let keymap = Keymap::default(); // of an editor: `editor.keymap`
keymap.register(EditorAction {
    category: categories::GENERAL.to_owned(),
    defaults: Bindings { primary: KeyChord::key(F5), secondary: KeyChord::ctrl('R' as i32) },
    when: KeyContext::with_project().and(KeyContext::not_typing()),
    ..EditorAction::new("mymod:run", |_| {
        println!("run");
        true // false gives the chord to the next one
    })
});

let mut pressed = KeymapContext { chord: KeyChord::key(F5), ..KeymapContext::default() };
assert!(keymap.dispatch(&pressed).is_none(), "there is no project");
pressed.has_project = true;
assert_eq!(keymap.dispatch(&pressed).unwrap().id, "mymod:run");
assert_eq!(KeyChord::parse("ctrl+shift+s").unwrap().shown(), "Ctrl+Shift+S");
```

`register` returns a `Subscription`: a project should unsubscribe in `on_close`, since the keymap outlives it. The user
rebinds keys on a page of the settings, and a conflict is shown there and allowed.

## Settings

[`editor/settings`](../crates/ldlib2/src/editor/settings/mod.rs). A page is a `Settings`: `id`, `path` (`Parent.Child` in
the tree of pages), `save`, `load`, `apply`, and rows by [`IConfigurable`](configurable.md).

| Page | Fields (default) |
|---|---|
| `BehaviorSettings` | `should_close_on_esc` (false), `restore_layout_on_project_open` (true), `restore_asset_browser_path` (true), `recent_project_count` (10) |
| `AppearanceSettings` | `stylesheet` (`ldlib2:lss/ore`), `custom_font` (false), `font`, `screen_scale` (−1, follow the game), `prefer_os_window` (false) |
| `KeymapSettings` | the chords the user has changed |

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::configurator::accessors::{IConfiguratorAccessor, ValueAccessor};
use ldlib2::configurator::core::{Binding, Configurable, ConfiguratorGroup, Editor, IConfigurable};
use ldlib2::editor::settings::{EditorSettings, Settings};
use serde_json::{json, Value};

#[derive(Default)]
struct Autosave(Rc<RefCell<bool>>);

impl IConfigurable for Autosave {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let (get, set) = (Rc::clone(&self.0), Rc::clone(&self.0));
        let binding = Binding::new(
            move || json!(*get.borrow()),
            move |value| {
                set.replace(value.as_bool().unwrap_or_default());
            },
        );
        let row = ValueAccessor::widget(json!(false), Editor::Toggle);
        father.add(row.create("mymod.autosave", binding, &Configurable::default()));
    }
}

impl Settings for Autosave {
    fn id(&self) -> &str {
        "mymod:autosave"
    }

    fn path(&self) -> &str {
        "General.Autosave"
    }

    fn save(&self) -> Value {
        json!(*self.0.borrow())
    }

    /// False when it makes no sense, and then nothing may have changed.
    fn load(&self, saved: &Value) -> bool {
        saved.as_bool().map(|on| self.0.replace(on)).is_some()
    }

    fn apply(&self) {}
}

let settings = EditorSettings::new("unused.json"); // of an editor: `editor.settings`
settings.register(Rc::new(Autosave::default()));
assert_eq!(settings.save()["mymod:autosave"], json!(false));
```

An editor reads its file when it is made, so a page registered later has to be loaded: after `register`, call
`editor.settings.load_from_file()` and then `editor.settings.apply()`. A file that cannot be read is not overwritten. It is kept beside the
new one as `….broken`.

## Inspector and history

| | |
|---|---|
| `editor.inspector` | An `Inspector` element. `inspector.widget::<Inspector>()?.inspect(object)`: see [configurable.md](configurable.md) |
| `editor.history` | A `HistoryView`: `push(name, action, source, execute)`, `undo`, `redo`, `go(n)`. 20 entries (`MAX_HISTORY`), `set_max` |

`InspectorView` is not a class: the editor's inspector tells the history of every edit by itself, for objects that
[have a recorder](configurable.md#history). One without cannot be undone.

## Resources

[`editor/resource`](../crates/ldlib2/src/editor/resource.rs). A **kind** of resource is a value, `ResourceKind`, and not a
class. A resource is a `serde_json::Value`.

| Java | Rust |
|---|---|
| `ColorsResource`, `TexturesResource`, `UIResource`, `IRendererResource` | `ResourceKind::colors()`, `textures()`, `uis(&kit)`, `renderers()` |
| a subclass of `Resource<T>` | `ResourceKind::new(name, icon, editing)`, and its fields |
| `ResourceInstance` | `ResourceLibrary::new(kind, &files)`: every provider of the kind |
| `BuiltinResourceProvider`, `FileResourceProvider` | `Provider::built_in`, `Provider::folder` |
| `IResourcePath` | `ResourcePath`: `built-in(name)`, `file(./ldlib2/assets/…)` |
| `Resources` with groups | `Resources::add`, `add_to(&group, &library)` |
| `createSelectorDialog` | `pick_resource(..)` |

```rust
use std::rc::Rc;

use ldlib2::configurator::core::Editor;
use ldlib2::editor::resource::{Editing, Preset, ResourceKind, ResourceLibrary};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::utils::assets::{AssetFiles, AssetMounts, PackAssets};
use serde_json::json;

let icon = Texture::fill(-1);
let kind = ResourceKind {
    // What is no text is broken, and shown as that.
    read: Rc::new(|saved| saved.is_string().then(|| saved.clone())),
    built_in: vec![("hello".into(), json!("Hello"))],
    presets: vec![Preset::new("mymod.snippet.new", icon.clone(), json!(""))],
    // `Editing::Dialog(..)`: in a dialog. `Editing::View`: in a view of its own.
    ..ResourceKind::new("snippet", icon, Editing::Inspector(Editor::Text))
};
let files = Rc::new(AssetFiles {
    mounts: AssetMounts::new(&std::env::temp_dir().join("ldlib2-docs")),
    packs: PackAssets::new([]),
});
let library = ResourceLibrary::new(kind, &files);
let first = library.entries().into_iter().next().unwrap();
assert_eq!((first.name(), &*first.value().unwrap()), ("hello", &json!("Hello")));
assert_eq!(library.kind.suffix(), ".snippet.json");
```

- **Files end in `.<kind>.json`.** Java's are `.<kind>.nbt`, and are not read.
- For `Editing::View`, say what the view is: `editor_resources.on_open("snippet", |resource| Some(View { .. }))`.
  Without that, opening one does nothing.
- A provider is one of two: built in, or a folder. A third kind cannot be added.
- A pack's file can be used and not written: `Provider::set` gives `PermissionDenied`. Copy it to a folder first.
- A path that climbs out of the game's folder names no file. Java opens it.

![The resource panel](docs/images/editor-resources.png)
<!-- editor-resources.png: the resource strip with the colors kind open, providers on the left, a grid of colours on the right -->

## Asset browser

[`editor/browser.rs`](../crates/ldlib2/src/editor/browser.rs). Folders on the left, files on the right. It shows the real
file system through [`AssetFiles`](utils.md#assets), packs included.

[`crates/ldlib2-mod/src/editor.rs`](../crates/ldlib2-mod/src/editor.rs) is what a game wires it to: an
[`EditorResources`](../crates/ldlib2/src/editor/ui/resource_host.rs) made before the editor, an `AssetBrowser` rooted at
`ldlib2/assets` under the game's folder, and the four kinds of resources loaded when a project opens. A wasm has no
`create_dir_all`, so each kind writes its own settings first — that is what makes the folder there to browse.

| Can | Limit |
|---|---|
| Copy, move, rename, delete, new folder | Deleting a file that is no resource cannot be undone, and it asks |
| Search all folders by name, on a thread | The first 500 results |
| Make a folder a provider of resources | |
| Import files dropped from outside | One that is not in the assets folder is copied there |

## Scene editor

[`editor/ui/scene`](../crates/ldlib2/src/editor/ui/scene/mod.rs): `SceneEditor` is a [`Scene`](ui.md#elements) to fly
through, with objects in it (`SceneObject`) and a gizmo (`TransformGizmo`) to move, turn and scale a
[`Transform`](utils.md#math). `set_target` picks what the gizmo is on, and `on_gizmo` hears of drags. What is over the
blocks is a list, `items()`, that the host draws.

## The UI editor

[`gui/editor`](../crates/ldlib2/src/gui/editor/mod.rs): `XmlView` for a UI in XML, `TemplateView` for a `UITemplate`. With a
`Client` at hand:

```rust
use std::rc::Rc;

use ldlib2::client::Client;
use ldlib2::editor::ui::resource_host::EditorResources;
use ldlib2::editor::ui::shell::Editor;
use ldlib2::gui::editor::template_view;

fn ui_editor(client: &Client, editor: &Editor, resources: &Rc<EditorResources>) {
    let tools = client.editor_tools();
    ldlib2::gui::editor::install(editor, &tools); // `UIXmlProject`
    resources.on_open("ui", move |resource| template_view(&tools, resource)); // `UIResource`
}
```

![The UI editor](docs/images/ui-editor.png)
<!-- ui-editor.png: TemplateView: the element tree left, the preview in the middle, the inspector of a selected button right -->

## Files it writes

`EditorStore::new(game, &files)` decides where. Paths are from the game's folder. In
[the mod](../crates/ldlib2-mod/src/files.rs) `game` is `config/ldlib2`, and [`FileUtility`](utils.md) reads and writes
it through the game's `ConfigFiles`, so every file below lasts between runs.

![Closing the editor with a project that was never saved](docs/images/editor-ask.png)
<!-- editor-ask.png: in the game, /ldlib2_editor run again while the project was never saved. Rejecting ends the
     project, and ending one is what writes the layout down -->

| File | Holds |
|---|---|
| `ldlib2/editor_layouts/layout.<project type>.json` | the dock and floating windows, last closed wins |
| `ldlib2/editor_layouts/projects.json` | recent projects, and the folder the browser showed for each |
| `ldlib2/editor_layouts/resource_views.json` | the strip of resource tabs, by editor |
| `config/ldlib2/editor.json` | the settings |
| `ldlib2/assets/…` | projects, by default |

## What is not here

| Java | Instead |
|---|---|
| Extending `Editor`, `View`, `ProjectType`, `Resource` | options, structs of closures, and a trait for projects |
| A window of the system, GLFW | `EditorHost::open_window`, for the host |
| `Editor.emptyEditor`, `getHostedEditor`, `View.getEditor` | hand the editor to what needs it. `()` is a `ResourceHost` |
| `PackResourceManager`, `EditorResourceEvent` | new packs are a new `AssetFiles`; `ResourceLibrary::add` |
| `ClipboardManager` | text, by `Game::clipboard` |
| Text, animation and stack textures among the texture resources | a [`Texture`](ui.md#textures) cannot be one |
| Notices about errors in a log | returned `io::Error`s, or a dialog over the editor |

What the editor tests leave out: [`tests/editor/main.rs`](../crates/ldlib2/tests/editor/main.rs).
