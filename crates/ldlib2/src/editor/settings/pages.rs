//! `BehaviorSettings`, `AppearanceSettings` and `KeymapSettings` — the pages every editor has.
//!
//! The first two are a struct that serde writes, and a row for each of its fields. Java declares both
//! with annotations, and a [`FieldHolder`](crate::syncdata::FieldHolder) is what stands for those where
//! something is synced. Nothing is here, so a field is its name in the file.
//!
//! What a page changes about the window is [`AppearanceHost`]'s to do. The stylesheets are changed here:
//! they are the UI's, and the page has the element the editor is.
//!
//! The theme, the font and the scale go where the editor goes. An editor that is in no UI has no scale
//! anywhere, so applying the page then, as an editor that is being made does, leaves the game's alone. See
//! [`window`](crate::editor::ui::window) for whose it is.
//!
//! # Deviations
//!
//! - The scale is applied with the rest. In Java picking one applies it at once, and calling it off
//!   leaves the window as it is.
//! - A stylesheet that is not there leaves the one that is, as in Java, but a theme is put on the UI
//!   anew whenever the page is applied. Java looks which of the two sheets changed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use glam::IVec2;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_value, json, to_value};

use super::Settings;
use crate::configurator::core::{
    Binding, ConfigNumber, ConfigSearch, Configurator, ConfiguratorGroup, ConfiguratorKind, Editor,
    IConfigurable, NumberEditor, NumberType, Registry, ValueConfigurator,
};
use crate::configurator::ui::pick::Choices;
use crate::configurator::ui::{CustomEditor, Edit};
use crate::editor::keymap::page::KeymapPage;
use crate::editor::keymap::{
    Bindings, EditorAction, KeyChord, Keymap, Overrides, conflicts_with, override_bindings,
};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::style::engine::{StyleEngine, StyleOrigin, Stylesheet, StylesheetManager};
use crate::gui::ui::widget::{EventKind, UIElement, WeakUIElement};
use crate::utils::data::CompoundTag;
use crate::utils::search::ResultSink;

/// All of a struct, as one value. One that does not fit is not written.
pub(crate) fn whole<T: Serialize + DeserializeOwned + 'static>(data: &Rc<RefCell<T>>) -> Binding {
    let (read, write) = (Rc::clone(data), Rc::clone(data));
    Binding::new(
        move || to_value(&*read.borrow()).unwrap_or_default(),
        move |value| {
            if let Ok(value) = from_value(value) {
                write.replace(value);
            }
        },
    )
}

/// The row of one field of it.
pub(crate) fn field(
    whole: &Binding,
    key: &'static str,
    name: &str,
    editor: Editor,
) -> Configurator {
    let binding = whole.focus(
        CompoundTag::new(),
        move |all: &CompoundTag| all.get(key).cloned().unwrap_or_default(),
        move |mut all, value| {
            all.insert(key.to_owned(), value.clone());
            Some(all)
        },
    );
    let value = ValueConfigurator {
        editor,
        binding,
        default: Value::Null,
        force_update: true,
        children: None,
    };
    Configurator {
        source_field: Some(key.to_owned()),
        ..Configurator::new(name, ConfiguratorKind::Value(value))
    }
}

fn load_into<T: DeserializeOwned>(data: &RefCell<T>, saved: &Value) -> bool {
    let loaded = from_value(saved.clone());
    loaded.map(|loaded| data.replace(loaded)).is_ok()
}

// ---- behavior ----

/// The fields of `BehaviorSettings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Behavior {
    /// `shouldCloseOnEsc` — from before there was a keymap. It has no row, and is there to be read by who
    /// carries it over: see [`KeymapSettings::bind_if_unset`].
    pub should_close_on_esc: bool,
    /// `restoreLayoutOnProjectOpen`.
    pub restore_layout_on_project_open: bool,
    /// `restoreAssetBrowserPath`.
    pub restore_asset_browser_path: bool,
    /// `recentProjectCount`, from 0 to 50.
    pub recent_project_count: i32,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            should_close_on_esc: false,
            restore_layout_on_project_open: true,
            restore_asset_browser_path: true,
            recent_project_count: 10,
        }
    }
}

/// `BehaviorSettings`. There is nothing to apply: who goes by one of them asks.
#[derive(Default)]
pub struct BehaviorSettings(Rc<RefCell<Behavior>>);

impl BehaviorSettings {
    /// `ID`.
    pub const ID: &str = "ldlib2:behavior";

    /// As they are now.
    pub fn get(&self) -> Behavior {
        self.0.borrow().clone()
    }

    /// The setters.
    pub fn set(&self, behavior: Behavior) {
        self.0.replace(behavior);
    }
}

impl IConfigurable for BehaviorSettings {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let whole = whole(&self.0);
        let range = ConfigNumber::range(0.0, 50.0);
        let count = NumberEditor::new(NumberType::Integer, Some(&range));
        for (key, name, editor) in [
            (
                "restoreLayoutOnProjectOpen",
                "settings.ldlib2.behavior.restoreLayoutOnProjectOpen",
                Editor::Toggle,
            ),
            (
                "restoreAssetBrowserPath",
                "settings.ldlib2.behavior.restoreAssetBrowserPath",
                Editor::Toggle,
            ),
            (
                "recentProjectCount",
                "settings.ldlib2.behavior.recentProjectCount",
                Editor::Number(count),
            ),
        ] {
            father.add(field(&whole, key, name, editor));
        }
    }
}

impl Settings for BehaviorSettings {
    fn id(&self) -> &str {
        Self::ID
    }

    fn path(&self) -> &str {
        "Behavior"
    }

    fn save(&self) -> Value {
        json!(self.get())
    }

    fn load(&self, saved: &Value) -> bool {
        load_into(&self.0, saved)
    }

    fn apply(&self) {}
}

// ---- appearance ----

/// `OffscreenSurface.FOLLOW_GAME`, and in the game's window whatever scale that has.
pub const FOLLOW_GAME: i32 = -1;

/// The fields of `AppearanceSettings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    /// `stylesheet` — the theme.
    pub stylesheet: String,
    /// `customFont` — whether the text is in [`Self::font`], whatever the theme says.
    pub custom_font: bool,
    /// `font`.
    pub font: String,
    /// `screenScale`. 0 is as large as fits, and [`FOLLOW_GAME`] none of its own.
    #[serde(rename = "windowSize")]
    pub screen_scale: i32,
    /// `preferOsWindow` — whether the editor is in a window of its own, beside the game's.
    pub prefer_os_window: bool,
    editor_window_x: i32,
    editor_window_y: i32,
    editor_window_width: i32,
    editor_window_height: i32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            stylesheet: StylesheetManager::theme("ore"),
            custom_font: false,
            font: "ldlib2:jetbrains_mono_bold".to_owned(),
            screen_scale: FOLLOW_GAME,
            prefer_os_window: false,
            editor_window_x: i32::MIN,
            editor_window_y: i32::MIN,
            editor_window_width: 0,
            editor_window_height: 0,
        }
    }
}

impl Appearance {
    /// `getEditorWindowBounds` — where its window was left, and how large. `None` until it had one.
    pub fn window(&self) -> Option<(IVec2, IVec2)> {
        let size = IVec2::new(self.editor_window_width, self.editor_window_height);
        let at = IVec2::new(self.editor_window_x, self.editor_window_y);
        size.cmpgt(IVec2::ZERO).all().then_some((at, size))
    }

    /// `setEditorWindowBounds`.
    pub fn with_window(self, at: IVec2, size: IVec2) -> Self {
        Self {
            editor_window_x: at.x,
            editor_window_y: at.y,
            editor_window_width: size.x,
            editor_window_height: size.y,
            ..self
        }
    }
}

/// What the page asks of the game and of the window the editor is in: `StylesheetManager`, the font
/// manager, `EditorWindow` and the options. `()` has none of it.
pub trait AppearanceHost {
    /// `StylesheetManager.getAllPackStylesheets`.
    fn stylesheets(&self) -> Vec<String> {
        Vec::new()
    }

    /// `StylesheetManager.getStylesheet`.
    fn stylesheet(&self, _location: &str) -> Option<Stylesheet> {
        None
    }

    /// `fontManager.fontSets.containsKey`.
    fn has_font(&self, _id: &str) -> bool {
        false
    }

    /// `isInOsWindow` — whether the editor is in a window of its own.
    fn is_in_own_window(&self) -> bool {
        false
    }

    /// `popOutToOsWindow` and `dockIntoGameWindow`. Only asked for once the editor is in a UI.
    fn set_own_window(&self, _is_own: bool) {}

    /// `calculateScale(0, …)` and `getMaxGuiScale` — the largest scale there is room for.
    fn max_scale(&self) -> i32 {
        0
    }

    /// `setGuiScale` — of the window the editor is in. [`FOLLOW_GAME`] only for one of its own. Never called
    /// for an editor that is not shown.
    fn set_scale(&self, _scale: i32) {}
}

impl AppearanceHost for () {}

/// `AppliedSheets` — what the page last put on a UI.
#[derive(Default)]
struct Applied {
    engine: Option<StyleEngine<UIElement>>,
    theme: Option<Stylesheet>,
    font: Option<Stylesheet>,
}

/// `AppearanceSettings`.
pub struct AppearanceSettings {
    editor: WeakUIElement,
    host: Rc<dyn AppearanceHost>,
    data: Rc<RefCell<Appearance>>,
    applied: RefCell<Applied>,
    /// The editor may go from one UI to another before it was first applied.
    is_applied: Cell<bool>,
    /// It is in another UI than the one it last had its scale in.
    is_moved: Cell<bool>,
}

impl AppearanceSettings {
    /// `ID`.
    pub const ID: &str = "ldlib2:appearance";

    /// Of an editor. Once applied, its sheets go where that goes.
    pub fn new(editor: &UIElement, host: impl AppearanceHost + 'static) -> Rc<Self> {
        let page = Rc::new(Self {
            editor: editor.downgrade(),
            host: Rc::new(host),
            data: Rc::default(),
            applied: RefCell::default(),
            is_applied: Cell::new(false),
            is_moved: Cell::new(false),
        });
        let own = Rc::downgrade(&page);
        editor.on(EventKind::UiChanged, move |event| {
            if let Some(page) = own.upgrade().filter(|page| page.is_applied.get()) {
                page.apply_stylesheets();
                // Of several editors in a window, only the one in front has a say.
                page.is_moved.set(event.current.is_displayed());
            }
        });
        // Whoever shows it is in the middle of that when the UI changes, and has yet to say what in.
        let own = Rc::downgrade(&page);
        editor.on(EventKind::Tick, move |_| {
            if let Some(page) = own.upgrade().filter(|page| page.is_moved.get()) {
                page.apply_scale();
            }
        });
        page
    }

    /// As they are now.
    pub fn get(&self) -> Appearance {
        self.data.borrow().clone()
    }

    /// The setters.
    pub fn set(&self, appearance: Appearance) {
        self.data.replace(appearance);
    }

    /// `applyStylesheets` — takes the theme and the font off the UI they are on, and puts them on the one
    /// the editor is in.
    fn apply_stylesheets(&self) {
        let data = self.get();
        let before = self.applied.take();
        if let Some(engine) = &before.engine {
            for sheet in [&before.theme, &before.font].into_iter().flatten() {
                engine.remove_stylesheet(sheet);
            }
        }
        // One that is gone, with its resource pack, leaves the one there is.
        let theme = self.host.stylesheet(&data.stylesheet).or(before.theme);
        let editor = self.editor.upgrade();
        let has_font = data.custom_font && self.host.has_font(&data.font);
        let font = editor.as_ref().filter(|_| has_font);
        let font = font.and_then(|editor| font_sheet(editor, &data.font));
        let ui = editor.and_then(|editor| editor.ui());
        let engine = ui.map(|ui| ui.styles().clone());
        if let Some(engine) = &engine {
            for sheet in [&theme, &font].into_iter().flatten() {
                engine.add_stylesheet(sheet.clone());
            }
        }
        self.applied.replace(Applied {
            engine,
            theme,
            font,
        });
    }

    /// `applyScreenScale` and `backInGameWindow` — has what the editor is shown in at its scale. Nothing
    /// happens while it is not shown, and without a scale of its own the game's window stays as the player
    /// has it.
    ///
    /// It does so by itself in the first tick somewhere else. Who shows it can have it earlier.
    pub fn apply_scale(&self) {
        let editor = self.editor.upgrade();
        if editor.is_none_or(|editor| editor.ui().is_none()) {
            return;
        }
        self.is_moved.set(false);
        let scale = self.data.borrow().screen_scale;
        if self.host.is_in_own_window() {
            self.host.set_scale(scale);
        } else if scale != FOLLOW_GAME {
            let scale = scale.clamp(0, self.host.max_scale().max(0));
            self.data.borrow_mut().screen_scale = scale;
            self.host.set_scale(scale);
        }
    }

    /// `searchStyles` — a theme is every file of its name, so it goes without the `.lss`.
    fn themes(&self) -> ConfigSearch {
        let themes = self.host.stylesheets().into_iter();
        let themes = themes.map(|file| file.strip_suffix(".lss").unwrap_or(&file).to_owned());
        let themes: Arc<[String]> = themes.collect();
        ConfigSearch {
            search: Arc::new(move |word: &str, results: &ResultSink<'_, Value>| {
                let word = word.to_lowercase();
                for theme in themes.iter() {
                    let is_found = theme.to_lowercase().contains(&word);
                    if is_found && !results.accept(theme.as_str().into()) {
                        return;
                    }
                }
            }),
            default: json!(Appearance::default().stylesheet),
            result_text: Rc::new(|theme| theme.as_str().unwrap_or_default().to_owned()),
        }
    }

    /// The scales there are to pick from.
    fn scales(&self) -> Choices {
        let is_own = self.host.is_in_own_window();
        let set = self.data.borrow().screen_scale;
        // Its own window may be smaller now than when that was picked.
        let most = self.host.max_scale().max(if is_own { set } else { 0 });
        let first = if is_own { FOLLOW_GAME } else { 0 };
        Choices::new((first..=most).map(Value::from), |scale| {
            match scale.as_i64() {
                Some(0) => "options.guiScale.auto".to_owned(),
                Some(scale) if scale > 0 => scale.to_string(),
                _ => "editor.window.scale.follow_game".to_owned(),
            }
        })
    }
}

/// `createFontSheet`. A code editor keeps its own, in which the letters are as wide as each other.
fn font_sheet(editor: &UIElement, font: &str) -> Option<Stylesheet> {
    let registry = editor.style_bag().registry();
    let sheet = Stylesheet::parse(registry, &format!("*:not(code-editor) {{ font: {font}; }}"));
    Stylesheet::new(sheet.rules(), StyleOrigin::User)
}

impl IConfigurable for AppearanceSettings {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let whole = whole(&self.data);
        let scales = Editor::Custom(Rc::new(self.scales()));
        let font = "settings.ldlib2.appearance.customFont";
        let window = "settings.ldlib2.appearance.preferOsWindow";
        let rows = [
            ("stylesheet", "stylesheet", Editor::Search(self.themes())),
            (
                "windowSize",
                "ldlib.gui.editor.menu.view.window_size",
                scales,
            ),
            ("customFont", font, Editor::Toggle),
            (
                "font",
                "settings.ldlib2.appearance.font",
                Editor::Id(Some(Registry::Font)),
            ),
            ("preferOsWindow", window, Editor::Toggle),
        ];
        for (key, name, editor) in rows {
            let has_tips = name == font || name == window;
            father.add(Configurator {
                tips: has_tips
                    .then(|| format!("{name}.tips"))
                    .into_iter()
                    .collect(),
                ..field(&whole, key, name, editor)
            });
        }
    }
}

impl Settings for AppearanceSettings {
    fn id(&self) -> &str {
        Self::ID
    }

    fn path(&self) -> &str {
        "Appearance"
    }

    fn save(&self) -> Value {
        json!(self.get())
    }

    fn load(&self, saved: &Value) -> bool {
        load_into(&self.data, saved)
    }

    fn apply(&self) {
        self.is_applied.set(true);
        self.apply_stylesheets();
        let editor = self.editor.upgrade();
        let is_own = self.data.borrow().prefer_os_window;
        // While it is being built there is nowhere to move it from.
        if editor.is_some_and(|editor| editor.ui().is_some())
            && self.host.is_in_own_window() != is_own
        {
            self.host.set_own_window(is_own);
        }
        self.apply_scale();
    }
}

// ---- the keymap ----

/// `KeymapSettings` — the chords the user has changed. A handle: a clone is the same page.
///
/// Only those are saved, so that a default that changes reaches who never touched it. Those of actions
/// that are not here are kept, for they are another editor's.
#[derive(Clone)]
pub struct KeymapSettings {
    keymap: Keymap,
    overrides: Rc<RefCell<Overrides>>,
    /// What was in the file and makes no sense here, as it was.
    unread: Rc<RefCell<CompoundTag>>,
}

impl KeymapSettings {
    /// `ID`.
    pub const ID: &str = "ldlib2:keymap";

    /// For the actions of `keymap`, and with nothing changed.
    pub fn new(keymap: &Keymap) -> Self {
        Self {
            keymap: keymap.clone(),
            overrides: Rc::default(),
            unread: Rc::default(),
        }
    }

    /// `getActions`.
    pub fn actions(&self) -> Vec<Rc<EditorAction>> {
        self.keymap.actions()
    }

    /// `bindingsOf` — as the page has it, applied or not.
    pub fn bindings_of(&self, action: &EditorAction) -> Bindings {
        let set = self.overrides.borrow().get(&action.id).copied();
        set.unwrap_or(action.defaults)
    }

    /// `isOverridden`.
    pub fn is_overridden(&self, id: &str) -> bool {
        self.overrides.borrow().contains_key(id)
    }

    /// `setBindings`, and with the defaults `reset`.
    pub fn set_bindings(&self, action: &EditorAction, bindings: Bindings) {
        let mut overrides = self.overrides.borrow_mut();
        override_bindings(&mut overrides, &action.id, bindings, Some(action.defaults));
    }

    /// `bindIfUnset` — for a setting from before there was a keymap, unless the user has said otherwise.
    pub fn bind_if_unset(&self, id: &str, chord: KeyChord) {
        let mut overrides = self.overrides.borrow_mut();
        overrides
            .entry(id.to_owned())
            .or_insert(Bindings::of(chord));
    }

    /// `conflictsWith` — who else answers to a chord, as the page has it.
    pub fn conflicts_with(&self, action: &EditorAction, chord: KeyChord) -> Vec<Rc<EditorAction>> {
        let bindings = |action: &EditorAction| self.bindings_of(action);
        conflicts_with(&self.actions(), bindings, &action.id, chord)
    }
}

/// The page is a widget and not rows, for it has a search that hides some.
impl CustomEditor for KeymapSettings {
    /// It writes to the settings itself.
    fn accept(&self, _: &Value) -> Option<Value> {
        None
    }

    fn create(&self, kit: &Toolkit, _: &ValueConfigurator, _: Edit) -> UIElement {
        kit.element(KeymapPage::new(kit, self))
    }
}

impl IConfigurable for KeymapSettings {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let page = ValueConfigurator {
            editor: Editor::Custom(Rc::new(self.clone())),
            binding: Binding::new(|| Value::Null, |_| {}),
            default: Value::Null,
            force_update: false,
            children: None,
        };
        father.add(Configurator::new("", ConfiguratorKind::Value(page)));
    }
}

impl Settings for KeymapSettings {
    fn id(&self) -> &str {
        Self::ID
    }

    fn path(&self) -> &str {
        "Keymap"
    }

    fn save(&self) -> Value {
        let mut saved = self.unread.borrow().clone();
        for (id, bindings) in &*self.overrides.borrow() {
            saved.insert(id.clone(), json!(bindings));
        }
        saved.into()
    }

    /// A chord of a key that is not known here, which a newer version may have written, does nothing,
    /// and is written again as it was. In Java it costs all the others.
    fn load(&self, saved: &Value) -> bool {
        let Some(saved) = saved.as_object() else {
            return false;
        };
        let read = |(id, both): (&String, _)| Some((id.clone(), Bindings::read(both)?));
        let overrides: Overrides = saved.iter().filter_map(read).collect();
        let mut unread = saved.clone();
        unread.retain(|id, _| !overrides.contains_key(id));
        self.unread.replace(unread);
        self.overrides.replace(overrides);
        true
    }

    fn apply(&self) {
        self.keymap.set_overrides(self.overrides.borrow().clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::keymap::actions;
    use crate::editor::settings::EditorSettings;
    use crate::gui::ui::elements::edit::keys;
    use crate::gui::ui::elements::fixture::Bench;
    use crate::gui::ui::style::properties::PropertyRegistry as P;
    use crate::gui::ui::style::values::StyleValue;

    /// What the page asked for.
    #[derive(Clone, Default)]
    struct Window {
        sheets: Rc<RefCell<StylesheetManager>>,
        is_own: Rc<Cell<bool>>,
        scale: Rc<Cell<Option<i32>>>,
    }

    impl AppearanceHost for Window {
        fn stylesheets(&self) -> Vec<String> {
            self.sheets.borrow().packs().map(str::to_owned).collect()
        }

        fn stylesheet(&self, location: &str) -> Option<Stylesheet> {
            self.sheets.borrow().get(location)
        }

        fn has_font(&self, id: &str) -> bool {
            id == "test:font"
        }

        fn is_in_own_window(&self) -> bool {
            self.is_own.get()
        }

        fn set_own_window(&self, is_own: bool) {
            self.is_own.set(is_own);
        }

        fn max_scale(&self) -> i32 {
            4
        }

        fn set_scale(&self, scale: i32) {
            self.scale.set(Some(scale));
        }
    }

    fn window(bench: &Bench) -> Window {
        let window = Window::default();
        let file = |name: &str, z: i32| {
            (
                format!("ldlib2:lss/{name}.lss"),
                format!("* {{ z-index: {z}; }}"),
            )
        };
        let registry = bench.kit.elements.properties();
        let files = [file("ore", 3), file("mc", 4)];
        window.sheets.borrow_mut().reload(registry, files);
        window
    }

    #[test]
    fn a_theme_and_a_font_go_with_the_editor() {
        let bench = Bench::new();
        let window = window(&bench);
        let editor = bench.kit.element("editor", "width: 10; height: 10");
        let page = AppearanceSettings::new(&editor, window.clone());
        let ui = bench.show(&editor);
        let z = || {
            ui.settle();
            editor.style().z_index()
        };
        assert_eq!(z(), 0, "not before it is applied");
        page.apply();
        assert_eq!((z(), ui.styles().stylesheets().len()), (3, 2));
        page.set(Appearance {
            stylesheet: StylesheetManager::theme("mc"),
            custom_font: true,
            font: "test:font".to_owned(),
            ..page.get()
        });
        page.apply();
        assert_eq!((z(), ui.styles().stylesheets().len()), (4, 3));
        let font = Some(StyleValue::Identifier("test:font".to_owned()));
        assert_eq!(editor.style_bag().get(P::FONT), font);

        // One that is not there leaves the one that is. A font that is not there is none.
        page.set(Appearance {
            stylesheet: "gone:lss/theme".to_owned(),
            font: "gone:font".to_owned(),
            ..page.get()
        });
        page.apply();
        assert_eq!((z(), ui.styles().stylesheets().len()), (4, 2));

        let other = bench.show(&bench.kit.element("other", ""));
        editor.remove_self();
        assert_eq!(ui.styles().stylesheets().len(), 1);
        other.root().add_child(&editor);
        other.settle();
        assert_eq!(editor.style().z_index(), 4);
        // Nothing here keeps the editor.
        let weak = editor.downgrade();
        editor.remove_self();
        drop(editor);
        other.settle();
        assert!(weak.upgrade().is_none());
        page.apply();
    }

    #[test]
    fn the_scale_is_for_the_window_the_editor_is_in() {
        let bench = Bench::new();
        let window = window(&bench);
        let editor = bench.kit.element("editor", "");
        let page = AppearanceSettings::new(&editor, window.clone());
        page.apply();
        assert_eq!(window.scale.get(), None, "the player's own stands");
        let set = |scale, prefer_os_window| {
            page.set(Appearance {
                screen_scale: scale,
                prefer_os_window,
                ..page.get()
            });
            page.apply();
            (window.scale.get(), window.is_own.get())
        };
        assert_eq!(set(9, true), (None, false), "it is not shown yet");
        assert_eq!(page.get().screen_scale, 9, "nobody knows what fits");
        assert_eq!(set(9, false), (None, false));
        let _ui = bench.show(&editor);
        page.apply();
        assert_eq!(window.scale.get(), Some(4));
        assert_eq!(page.get().screen_scale, 4);
        let settings = EditorSettings::new("");
        settings.register(Rc::clone(&page) as _);
        page.set(Appearance {
            screen_scale: 9,
            ..page.get()
        });
        settings.apply();
        assert!(!settings.is_dirty(), "it is as large as it gets");
        assert!(!page.scales().candidates.contains(&json!(FOLLOW_GAME)));
        assert_eq!(set(FOLLOW_GAME, true), (Some(FOLLOW_GAME), true));
        let scales = page.scales();
        assert_eq!(scales.candidates, [-1, 0, 1, 2, 3, 4].map(Value::from));
        assert_eq!((scales.name)(&json!(3)), "3");
        assert_eq!((scales.name)(&json!(-1)), "editor.window.scale.follow_game");
        assert_eq!(set(2, false), (Some(2), false));

        // In another UI it has it again, in the first tick there.
        window.scale.take();
        editor.remove_self();
        let other = bench.show(&editor);
        assert_eq!(window.scale.get(), None);
        other.tick();
        assert_eq!(window.scale.take(), Some(2));
        other.tick();
        assert_eq!(window.scale.get(), None, "once");
    }

    #[test]
    fn a_page_is_written_as_java_writes_it() {
        let bench = Bench::new();
        let page = AppearanceSettings::new(&bench.kit.element("editor", ""), ());
        assert_eq!(page.get().window(), None);
        let (at, size) = (IVec2::new(-5, 7), IVec2::new(640, 480));
        page.set(page.get().with_window(at, size));
        assert_eq!(page.get().window(), Some((at, size)));
        let saved = json!({
            "stylesheet": "ldlib2:lss/ore",
            "customFont": false,
            "font": "ldlib2:jetbrains_mono_bold",
            "windowSize": -1,
            "preferOsWindow": false,
            "editorWindowX": -5,
            "editorWindowY": 7,
            "editorWindowWidth": 640,
            "editorWindowHeight": 480,
        });
        assert_eq!(page.save(), saved);
        // An older file has less in it.
        assert!(page.load(&json!({ "windowSize": 2 })));
        assert_eq!((page.get().screen_scale, page.get().window()), (2, None));
        assert!(!page.load(&json!({ "windowSize": "large" })));
        assert_eq!(page.get().screen_scale, 2);

        let mut group = ConfiguratorGroup::default();
        page.build_configurator(&mut group);
        let edit = |key: &str, value: Value| {
            let row = group.find(key).and_then(Configurator::as_value).unwrap();
            row.edit(value).is_some()
        };
        assert!(edit("customFont", json!(true)) && edit("windowSize", json!(0)));
        assert!(edit("stylesheet", json!("ldlib2:lss/mc")));
        assert!(!edit("windowSize", json!(1)), "there is no room for that");
        let now = page.get();
        assert_eq!((now.custom_font, now.screen_scale), (true, 0));
        assert_eq!(now.stylesheet, "ldlib2:lss/mc");
        assert_eq!(group.find("customFont").unwrap().tips.len(), 1);
    }

    #[test]
    fn chords_reach_the_keymap_when_they_are_applied() {
        let keymap = Keymap::default();
        let save = KeyChord::ctrl(83);
        let _save = keymap.register(EditorAction {
            defaults: Bindings::of(save),
            ..EditorAction::new(actions::SAVE, |_| true)
        });
        let settings = EditorSettings::new("");
        let page = KeymapSettings::new(&keymap);
        settings.register(Rc::new(page.clone()));
        settings.apply();
        let action = keymap.action(actions::SAVE).unwrap();
        let other = Bindings::of(KeyChord::key(keys::ENTER));
        page.set_bindings(&action, other);
        assert_eq!(keymap.bindings_of(actions::SAVE).primary, save);
        settings.apply();
        assert_eq!(keymap.bindings_of(actions::SAVE), other);
        page.set_bindings(&action, Bindings::default());
        settings.restore();
        assert_eq!(page.bindings_of(&action), other);

        // Another editor's are kept, and one that cannot be read costs no other.
        let saved = json!({
            "other:act": { "primary": "f5" },
            "other:new": { "primary": "f99" },
        });
        assert!(page.load(&saved));
        assert!(!page.is_overridden("other:new"));
        assert_eq!(page.save(), saved, "but it is not lost");
        // Until the user says something else.
        page.bind_if_unset("other:new", save);
        assert_eq!(page.save()["other:new"], json!({ "primary": "ctrl+s" }));
        assert!(!page.load(&json!([])));

        let escape = KeyChord::key(keys::ESCAPE);
        page.bind_if_unset(actions::CLOSE_EDITOR, escape);
        page.bind_if_unset(actions::CLOSE_EDITOR, save);
        page.bind_if_unset("other:act", escape);
        let expected = json!({
            "ldlib2:editor.close": { "primary": "escape" },
            "other:act": { "primary": "f5" },
            "other:new": { "primary": "ctrl+s" },
        });
        assert_eq!(page.save(), expected);
    }
}
