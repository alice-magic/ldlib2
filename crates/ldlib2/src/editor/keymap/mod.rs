//! `editor.keymap` — what an editor can do, and the keys that do it.
//!
//! An [`EditorAction`] has an id, the chords it answers to by default, and when it may run. A [`Keymap`]
//! has the actions of one editor and what the user has changed about their chords. [`Keymap::install`]
//! has it listen to the editor's keys.
//!
//! | Java | Here |
//! |---|---|
//! | `KeyChord` `KeyNames` | [`chord`] |
//! | `EditorAction` and its builder | [`EditorAction`], built with struct update syntax over [`EditorAction::new`] |
//! | `EditorActions` `KeymapCategories` | [`actions`] [`categories`] |
//! | `KeyContext` | [`KeyContext`], a predicate and how specific it is |
//! | `KeymapContext` `EditorKeymapDispatcher` | [`KeymapContext`] and [`Keymap::install`] |
//! | `Keymap` | [`Keymap`] |
//! | `Keymaps` | [`shortcut_tooltip`], which is given the keymap |
//! | `KeyChordField` `KeymapConfigurator` | [`page`] |
//!
//! # The keyboard
//!
//! Is the widget layer's. A key goes to what is focused and then up, so an editor hears of it last, when
//! nothing in it stopped it. [`Widget::owns_key`] and [`Widget::is_text_input`] say which keys something
//! wants without stopping them. [`UIEvent::is_keymap_resolved`] keeps the chords
//! [`ModularUI::key_pressed`](crate::gui::ui::widget::ModularUI::key_pressed) has built in out of it:
//! once the user moved "save" to another key, ctrl+S must not save.
//!
//! `KeymapContext` is an interface in Java so that a test can do without a game. An element is one here,
//! so it is a struct.
//!
//! # Deviations
//!
//! - An action with the same chord twice is not in conflict with itself.
//! - `Keymaps.of` finds the keymap by the `Editor` an element is in, and there is none of those yet.
//! - The chord after a menu entry is not grey. An entry has one text, and one colour.

pub mod chord;
pub mod page;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, from_value};

pub use chord::KeyChord;

use super::language_key;
use crate::gui::ui::widget::{EventKind, UIElement, UIEvent, Widget};
use crate::syncdata::Subscription;
use crate::utils::text::Localization;

/// `EditorActions` — the ids of what every editor can do. An action of a subclass or a project with one
/// of these takes its place.
pub mod actions {
    macro_rules! ids {
        ($($name:ident = $id:literal;)*) => {$(
            #[doc = concat!("`ldlib2:editor.", $id, "`.")]
            pub const $name: &str = concat!("ldlib2:editor.", $id);
        )*};
    }
    ids! {
        SAVE = "save";
        SAVE_AS = "save_as";
        OPEN_PROJECT = "open_project";
        SETTINGS = "settings";
        CLOSE_EDITOR = "close";
        UNDO = "undo";
        REDO = "redo";
        COPY = "copy";
        CUT = "cut";
        PASTE = "paste";
        DUPLICATE = "duplicate";
        SELECT_ALL = "select_all";
        FIND = "find";
        NEXT_VIEW = "next_view";
        PREVIOUS_VIEW = "previous_view";
        MAXIMIZE_PANE = "maximize_pane";
        MINIMIZE_WINDOW = "minimize_window";
        MAXIMIZE_WINDOW = "maximize_window";
    }
}

/// `KeymapCategories` — the groups the page has. They are translation keys, and any other will do.
pub mod categories {
    /// `GENERAL`.
    pub const GENERAL: &str = "keymap.category.ldlib2.general";
    /// `FILE`.
    pub const FILE: &str = "keymap.category.ldlib2.file";
    /// `EDIT`.
    pub const EDIT: &str = "keymap.category.ldlib2.edit";
    /// `VIEW`.
    pub const VIEW: &str = "keymap.category.ldlib2.view";
    /// `WINDOW`.
    pub const WINDOW: &str = "keymap.category.ldlib2.window";
}

/// `Keymap.Bindings` — the chords an action answers to: one, and maybe another. A chord that is not
/// there is not written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bindings {
    /// `primary`.
    #[serde(skip_serializing_if = "KeyChord::is_unbound")]
    pub primary: KeyChord,
    /// `secondary`.
    #[serde(skip_serializing_if = "KeyChord::is_unbound")]
    pub secondary: KeyChord,
}

impl Bindings {
    /// `BINDINGS_CODEC.parse` — `None` for what is none, which a chord that is not known here makes it.
    pub fn read(saved: &Value) -> Option<Self> {
        // Serde would take a list for one, too.
        from_value(saved.clone()).ok().filter(|_| saved.is_object())
    }

    /// The first alone.
    pub fn of(primary: KeyChord) -> Self {
        Self {
            primary,
            ..Self::default()
        }
    }

    /// Those that are there, each once.
    fn bound(self) -> impl Iterator<Item = KeyChord> {
        let second = Some(self.secondary).filter(|chord| *chord != self.primary);
        let both = [Some(self.primary), second].into_iter().flatten();
        both.filter(KeyChord::is_bound)
    }

    /// `matches`.
    pub fn matches(self, chord: KeyChord) -> bool {
        self.bound().any(|own| own == chord)
    }
}

/// `KeymapContext` — the moment a chord was pressed.
#[derive(Clone, Debug, Default)]
pub struct KeymapContext {
    /// `chord`.
    pub chord: KeyChord,
    /// `getFocusedElement`.
    pub focused: Option<UIElement>,
    /// The editor, past which nobody asks who is typing.
    pub editor: Option<UIElement>,
    /// `hasProject`.
    pub has_project: bool,
}

impl KeymapContext {
    /// What is focused, and what that is in, up to the editor.
    fn within_editor(&self) -> impl Iterator<Item = UIElement> {
        let mut is_past = false;
        let focused = self.focused.iter().flat_map(UIElement::ancestors);
        focused.take_while(move |element| {
            let is_in = !is_past;
            is_past = self.editor.as_ref() == Some(element);
            is_in
        })
    }

    /// `isFocusWithin` — whether the focus is on a `W` or inside of one.
    pub fn is_focus_within<W: Widget>(&self) -> bool {
        let mut focused = self.focused.iter().flat_map(UIElement::ancestors);
        focused.any(|element| element.widget::<W>().is_some())
    }

    /// `isTextInputFocused`.
    pub fn is_text_input_focused(&self) -> bool {
        self.within_editor()
            .any(|element| element.as_widget().is_text_input())
    }
}

/// `KeyContext` — when an action may run. Two can have the same chord, and the more specific is asked
/// first.
#[derive(Clone)]
pub struct KeyContext {
    test: Rc<dyn Fn(&KeymapContext) -> bool>,
    specificity: i32,
}

impl KeyContext {
    /// `SPECIFICITY_GLOBAL` — anywhere in the editor.
    pub const GLOBAL: i32 = 0;
    /// `SPECIFICITY_STATE` — depends on the editor, but not on where in it the user is.
    pub const STATE: i32 = 10;
    /// `SPECIFICITY_FOCUS` — depends on where the focus is.
    pub const FOCUS: i32 = 100;

    /// `of`.
    pub fn of(test: impl Fn(&KeymapContext) -> bool + 'static, specificity: i32) -> Self {
        Self {
            test: Rc::new(test),
            specificity,
        }
    }

    /// `global`.
    pub fn global() -> Self {
        Self::of(|_| true, Self::GLOBAL)
    }

    /// `focusWithin`.
    pub fn focus_within<W: Widget>() -> Self {
        Self::of(KeymapContext::is_focus_within::<W>, Self::FOCUS)
    }

    /// `withProject`.
    pub fn with_project() -> Self {
        Self::of(|context| context.has_project, Self::STATE)
    }

    /// `notTyping`.
    pub fn not_typing() -> Self {
        Self::of(|context| !context.is_text_input_focused(), Self::STATE)
    }

    /// `and` — both, and as specific as the more specific of them.
    pub fn and(self, other: Self) -> Self {
        let specificity = self.specificity.max(other.specificity);
        Self::of(
            move |context| self.test(context) && other.test(context),
            specificity,
        )
    }

    /// `test`.
    pub fn test(&self, context: &KeymapContext) -> bool {
        (self.test)(context)
    }

    /// `specificity`.
    pub fn specificity(&self) -> i32 {
        self.specificity
    }
}

/// `EditorAction` — something the editor can do.
#[derive(Clone)]
pub struct EditorAction {
    /// `id`, which a saved binding goes by.
    pub id: String,
    /// `category`, one of the [`categories`] or a key of its own.
    pub category: String,
    /// `displayName`, a translation key: at first `keymap.` and the id.
    pub name: String,
    /// `defaultPrimary` and `defaultSecondary`.
    pub defaults: Bindings,
    /// `when`.
    pub when: KeyContext,
    /// `priority` — which of two that are as specific is asked first, the higher.
    pub priority: i32,
    /// `handler`. False when it did nothing, and then the next that wants the chord is asked. That is how
    /// one key serves several panels.
    pub run: Rc<dyn Fn(&KeymapContext) -> bool>,
}

impl EditorAction {
    /// `builder(id).onAction(handler).build()` — without a chord, and everywhere.
    pub fn new(id: &str, run: impl Fn(&KeymapContext) -> bool + 'static) -> Self {
        Self {
            id: id.to_owned(),
            category: categories::GENERAL.to_owned(),
            name: language_key("keymap", id),
            defaults: Bindings::default(),
            when: KeyContext::global(),
            priority: 0,
            run: Rc::new(run),
        }
    }
}

/// What the user has changed, by the id of the action.
pub type Overrides = BTreeMap<String, Bindings>;

#[derive(Default)]
struct KeymapState {
    /// In the order they came, each with a number that goes up. One in place of another is where that was.
    actions: Vec<(u64, Rc<EditorAction>)>,
    overrides: Overrides,
    next: u64,
}

/// `Keymap` — a handle: a clone is the same keymap.
#[derive(Clone, Default)]
pub struct Keymap(Rc<RefCell<KeymapState>>);

impl Keymap {
    /// `register` — adds an action, in place of the one with that id. Unsubscribing takes it away again,
    /// but not one that came in its place.
    pub fn register(&self, action: EditorAction) -> Subscription {
        let id = action.id.clone();
        let mut state = self.0.borrow_mut();
        let own = state.next;
        state.next += 1;
        let entry = (own, Rc::new(action));
        match state.actions.iter_mut().find(|(_, known)| known.id == id) {
            Some(known) => *known = entry,
            None => state.actions.push(entry),
        }
        let keymap = Rc::downgrade(&self.0);
        Subscription::new(move || {
            if let Some(keymap) = keymap.upgrade() {
                let mut state = keymap.borrow_mut();
                state.actions.retain(|(number, _)| *number != own);
            }
        })
    }

    /// `registerAll`.
    pub fn register_all(&self, actions: impl IntoIterator<Item = EditorAction>) -> Subscription {
        let each = actions.into_iter().map(|action| self.register(action));
        each.fold(Subscription::noop(), Subscription::and_then)
    }

    /// `unregister`.
    pub fn unregister(&self, id: &str) {
        let mut state = self.0.borrow_mut();
        state.actions.retain(|(_, action)| action.id != id);
    }

    /// `getActions`, in the order they came, which is the one they are shown in.
    pub fn actions(&self) -> Vec<Rc<EditorAction>> {
        let state = self.0.borrow();
        let actions = state.actions.iter().map(|(_, action)| Rc::clone(action));
        actions.collect()
    }

    /// `getAction`.
    pub fn action(&self, id: &str) -> Option<Rc<EditorAction>> {
        self.actions().into_iter().find(|action| action.id == id)
    }

    /// `bindingsOf` — what the user has set, or else the default.
    pub fn bindings_of(&self, id: &str) -> Bindings {
        let set = self.0.borrow().overrides.get(id).copied();
        set.unwrap_or_else(|| self.default_bindings_of(id))
    }

    /// `defaultBindingsOf`. Nothing for an action that is not there.
    pub fn default_bindings_of(&self, id: &str) -> Bindings {
        self.action(id)
            .map(|action| action.defaults)
            .unwrap_or_default()
    }

    /// `isOverridden`.
    pub fn is_overridden(&self, id: &str) -> bool {
        self.0.borrow().overrides.contains_key(id)
    }

    /// `setBindings`. Back to the default is no override, so that it follows a default that changes.
    pub fn set_bindings(&self, id: &str, bindings: Bindings) {
        let defaults = self.action(id).map(|action| action.defaults);
        let mut state = self.0.borrow_mut();
        override_bindings(&mut state.overrides, id, bindings, defaults);
    }

    /// `resetBindings`.
    pub fn reset_bindings(&self, id: &str) {
        self.0.borrow_mut().overrides.remove(id);
    }

    /// `getOverrides`, with those of actions that are not here. They are another editor's.
    pub fn overrides(&self) -> Overrides {
        self.0.borrow().overrides.clone()
    }

    /// `setOverrides`, and with none `resetAllBindings`.
    pub fn set_overrides(&self, overrides: Overrides) {
        self.0.borrow_mut().overrides = overrides;
    }

    /// `candidates` — who answers to a chord: the most specific first, then the highest priority, then
    /// the last that came, so that a project goes before the editor.
    pub fn candidates(&self, chord: KeyChord) -> Vec<Rc<EditorAction>> {
        let mut actions = self.0.borrow().actions.clone();
        actions.retain(|(_, action)| self.bindings_of(&action.id).matches(chord));
        actions.sort_by_key(|(number, action)| {
            Reverse((action.when.specificity, action.priority, *number))
        });
        actions.into_iter().map(|(_, action)| action).collect()
    }

    /// `dispatch` — runs the first that wants the chord, may run, and does something. Gives that one.
    pub fn dispatch(&self, context: &KeymapContext) -> Option<Rc<EditorAction>> {
        let mut candidates = self.candidates(context.chord).into_iter();
        candidates.find(|action| action.when.test(context) && (action.run)(context))
    }

    /// `conflicts` — the chords that several answer to. That may well be meant: they can be about
    /// different panels.
    pub fn conflicts(&self) -> Vec<(KeyChord, Vec<Rc<EditorAction>>)> {
        let mut by_chord: Vec<(KeyChord, Vec<Rc<EditorAction>>)> = Vec::new();
        for action in self.actions() {
            for chord in self.bindings_of(&action.id).bound() {
                match by_chord.iter_mut().find(|(known, _)| *known == chord) {
                    Some((_, actions)) => actions.push(Rc::clone(&action)),
                    None => by_chord.push((chord, vec![Rc::clone(&action)])),
                }
            }
        }
        by_chord.retain(|(_, actions)| actions.len() > 1);
        by_chord
    }

    /// `shortcutHint` — a space and the chord, for the end of a menu entry. Empty without one.
    pub fn shortcut_hint(&self, id: &str) -> String {
        let shown = self.bindings_of(id).primary.shown();
        if shown.is_empty() {
            shown
        } else {
            format!(" {shown}")
        }
    }

    /// `menuLabel` — what a menu calls an action, with the chord after it.
    pub fn menu_label(&self, lang: &Localization, id: &str, key: &str) -> String {
        lang.format(key, &[]) + &self.shortcut_hint(id)
    }

    /// `new EditorKeymapDispatcher(editor).install()` — runs the actions for the keys pressed in
    /// `editor`, until unsubscribed.
    ///
    /// A key that something focused owns is left to that, whatever it is bound to.
    pub fn install(
        &self,
        editor: &UIElement,
        has_project: impl Fn() -> bool + 'static,
    ) -> Subscription {
        let keymap = self.clone();
        editor.on(EventKind::KeyDown, move |event: &mut UIEvent| {
            let chord = KeyChord::new(event.key_code, event.modifiers);
            if chord.is_unbound() {
                return;
            }
            // From here on it means what this keymap says, and be that nothing.
            event.is_keymap_resolved = true;
            let editor = event.current.clone();
            let context = KeymapContext {
                chord,
                focused: editor.ui().and_then(|ui| ui.focused()),
                editor: Some(editor),
                has_project: has_project(),
            };
            let owns = |element: UIElement| element.as_widget().owns_key(event);
            if context.within_editor().any(owns) {
                return;
            }
            if keymap.dispatch(&context).is_some() {
                // Nor for an editor this one is in.
                event.stop_propagation();
            }
        })
    }
}

/// Sets the bindings of an action whose defaults are these, or forgets them when they are the same.
pub(super) fn override_bindings(
    overrides: &mut Overrides,
    id: &str,
    bindings: Bindings,
    defaults: Option<Bindings>,
) {
    if defaults == Some(bindings) {
        overrides.remove(id);
    } else {
        overrides.insert(id.to_owned(), bindings);
    }
}

/// `conflictsWith` — who but `id` answers to a chord, when `bindings` says what each does. On the page
/// that is not yet what the keymap says.
pub fn conflicts_with(
    actions: &[Rc<EditorAction>],
    bindings: impl Fn(&EditorAction) -> Bindings,
    id: &str,
    chord: KeyChord,
) -> Vec<Rc<EditorAction>> {
    let others = actions.iter().filter(|action| action.id != id);
    others
        .filter(|action| bindings(action).matches(chord))
        .cloned()
        .collect()
}

/// `Keymaps.shortcutTooltip` — the chords of an action, for the tooltip of what runs it too. Without a
/// keymap that is `fallback`, a chord the UI has built in, and empty when the user has taken it away.
pub fn shortcut_tooltip(keymap: Option<&Keymap>, id: &str, fallback: &str) -> String {
    let Some(keymap) = keymap else {
        return fallback.to_owned();
    };
    let chords = keymap.bindings_of(id).bound();
    let chords: Vec<_> = chords.map(|chord| chord.shown()).collect();
    chords.join(" / ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::gui::ui::elements::edit::keys;
    use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::elements::{Bindable, controls::Button};

    const S: i32 = 83;

    type Log = Rc<RefCell<Vec<&'static str>>>;

    /// An action that writes its name down, and gives `does`.
    fn action(log: &Log, name: &'static str, chord: KeyChord, does: bool) -> EditorAction {
        let log = Rc::clone(log);
        EditorAction {
            defaults: Bindings::of(chord),
            ..EditorAction::new(name, move |_| {
                log.borrow_mut().push(name);
                does
            })
        }
    }

    fn press(keymap: &Keymap, chord: KeyChord) -> Option<String> {
        let context = KeymapContext {
            chord,
            ..KeymapContext::default()
        };
        keymap.dispatch(&context).map(|action| action.id.clone())
    }

    fn ids(actions: &[Rc<EditorAction>]) -> Vec<&str> {
        actions.iter().map(|action| action.id.as_str()).collect()
    }

    #[test]
    fn a_binding_that_collides_is_reported_and_the_more_specific_runs() {
        let (keymap, log) = (Keymap::default(), Log::default());
        let save = KeyChord::ctrl(S);
        let project = |name, does| EditorAction {
            when: KeyContext::with_project(),
            ..action(&log, name, save, does)
        };
        let _all = keymap.register_all([
            action(&log, "a:editor", save, true),
            project("a:graph", false),
            EditorAction {
                priority: 1,
                ..action(&log, "a:urgent", save, false)
            },
            action(&log, "a:later", save, true),
            action(&log, "a:other", KeyChord::key(S), true),
        ]);
        let conflicts = keymap.conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, save);
        assert_eq!(
            ids(&conflicts[0].1),
            ["a:editor", "a:graph", "a:urgent", "a:later"]
        );
        // The most specific, the highest, the last.
        let order = ["a:graph", "a:urgent", "a:later", "a:editor"];
        assert_eq!(ids(&keymap.candidates(save)), order);

        // One that is not in its context is not asked, and one that does nothing passes it on.
        assert_eq!(press(&keymap, save).as_deref(), Some("a:later"));
        assert_eq!(log.take(), ["a:urgent", "a:later"]);
        let context = KeymapContext {
            chord: save,
            has_project: true,
            ..KeymapContext::default()
        };
        keymap.dispatch(&context);
        assert_eq!(log.take(), ["a:graph", "a:urgent", "a:later"]);
        assert_eq!(press(&keymap, KeyChord::ctrl(S).with_shift()), None);
        assert_eq!(press(&keymap, KeyChord::UNBOUND), None);

        // Moving one of them away.
        keymap.set_bindings("a:later", Bindings::of(KeyChord::key(S)));
        assert_eq!(press(&keymap, save).as_deref(), Some("a:editor"));
        assert_eq!(keymap.conflicts().len(), 2);
        let bindings = |action: &EditorAction| keymap.bindings_of(&action.id);
        let others = conflicts_with(&keymap.actions(), bindings, "a:later", KeyChord::key(S));
        assert_eq!(ids(&others), ["a:other"]);
        let none = conflicts_with(&keymap.actions(), bindings, "", KeyChord::UNBOUND);
        assert!(none.is_empty());

        // An action with one chord twice is alone.
        let alone = Keymap::default();
        let twice = Bindings {
            primary: save,
            secondary: save,
        };
        let _one = alone.register(EditorAction {
            defaults: twice,
            ..action(&log, "a:twice", save, true)
        });
        assert!(alone.conflicts().is_empty());
        assert_eq!(shortcut_tooltip(Some(&alone), "a:twice", ""), "Ctrl+S");
    }

    #[test]
    fn what_the_user_changed_is_kept_and_nothing_else() {
        let (keymap, log) = (Keymap::default(), Log::default());
        let save = KeyChord::ctrl(S);
        let _save = keymap.register(action(&log, actions::SAVE, save, true));
        let other = Bindings::of(KeyChord::key(keys::ENTER));
        keymap.set_bindings(actions::SAVE, other);
        keymap.set_bindings("other:editor", Bindings::default());
        assert!(keymap.is_overridden(actions::SAVE));
        let saved = json!(keymap.overrides());
        let expected = json!({
            "ldlib2:editor.save": { "primary": "enter" },
            "other:editor": {},
        });
        assert_eq!(saved, expected);
        let read: Overrides = serde_json::from_value(saved).unwrap();
        assert_eq!(read, keymap.overrides());

        // Back to the default is no override. Of one that is not here, nobody knows the default.
        keymap.set_bindings(actions::SAVE, Bindings::of(save));
        assert_eq!(keymap.overrides().len(), 1);
        assert_eq!(keymap.bindings_of(actions::SAVE).primary, save);
        keymap.set_bindings(actions::SAVE, other);
        keymap.reset_bindings(actions::SAVE);
        assert_eq!(keymap.bindings_of(actions::SAVE).primary, save);
        assert_eq!(keymap.bindings_of("nobody"), Bindings::default());
    }

    #[test]
    fn an_action_takes_the_place_of_another() {
        let (keymap, log) = (Keymap::default(), Log::default());
        let chord = KeyChord::key(S);
        let mut first = keymap.register(action(&log, "a:x", chord, true));
        let _y = keymap.register(action(&log, "a:y", KeyChord::UNBOUND, true));
        let mut second = keymap.register(EditorAction {
            category: "mine".to_owned(),
            ..action(&log, "a:x", chord, true)
        });
        assert_eq!(ids(&keymap.actions()), ["a:x", "a:y"]);
        first.unsubscribe();
        assert_eq!(
            keymap.action("a:x").unwrap().category,
            "mine",
            "its successor stays"
        );
        second.unsubscribe();
        keymap.unregister("a:y");
        assert!(keymap.actions().is_empty());
        let mut all = keymap.register_all(["b:1", "b:2"].map(|id| action(&log, id, chord, true)));
        assert_eq!(keymap.actions().len(), 2);
        all.unsubscribe();
        assert!(keymap.actions().is_empty());
    }

    #[test]
    fn a_shortcut_is_named_where_it_can_be_seen() {
        let (keymap, log) = (Keymap::default(), Log::default());
        let _save = keymap.register(action(&log, actions::SAVE, KeyChord::ctrl(S), true));
        assert_eq!(
            keymap.action(actions::SAVE).unwrap().name,
            "keymap.ldlib2.editor.save"
        );
        let mut lang = Localization::default();
        lang.append([("menu.save".to_owned(), "Save".to_owned())]);
        let label = || keymap.menu_label(&lang, actions::SAVE, "menu.save");
        assert_eq!(label(), "Save Ctrl+S");
        let both = Bindings {
            secondary: KeyChord::key(keys::ENTER),
            ..keymap.bindings_of(actions::SAVE)
        };
        keymap.set_bindings(actions::SAVE, both);
        let tooltip = |keymap| shortcut_tooltip(keymap, actions::SAVE, "ctrl+s");
        assert_eq!(tooltip(Some(&keymap)), "Ctrl+S / Enter");
        assert_eq!(tooltip(None), "ctrl+s");
        keymap.set_bindings(actions::SAVE, Bindings::default());
        assert_eq!(
            (tooltip(Some(&keymap)), label()),
            (String::new(), "Save".to_owned())
        );
    }

    #[test]
    fn the_keys_of_an_editor_run_its_actions() {
        let bench = Bench::new();
        let (keymap, log) = (Keymap::default(), Log::default());
        let editor = bench.kit.element("editor", "width: 100; height: 50");
        let field = bench.load("<text-field/>");
        let button = bench.load("<button/>");
        button.set_focusable(true);
        editor.add_child(&field);
        editor.add_child(&button);
        let ui = bench.show(&editor);
        let _all = keymap.register_all([
            action(&log, "a:save", KeyChord::ctrl(S), true),
            action(&log, "a:letter", KeyChord::key(S), true),
            EditorAction {
                when: KeyContext::focus_within::<Button>().and(KeyContext::with_project()),
                ..action(&log, "a:button", KeyChord::key(S), true)
            },
            EditorAction {
                when: KeyContext::not_typing(),
                ..action(&log, "a:escape", KeyChord::key(keys::ESCAPE), true)
            },
        ]);
        let mut installed = keymap.install(&editor, || true);

        // What is being typed is not a shortcut, and a chord is.
        field.focus();
        ui.key_pressed(S, 0, NONE);
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!(log.take(), [""; 0]);
        ui.key_pressed(S, 0, CTRL);
        assert_eq!(log.take(), ["a:save"]);
        button.focus();
        ui.key_pressed(S, 0, NONE);
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        ui.key_pressed(340, 0, NONE);
        assert_eq!(log.take(), ["a:button", "a:escape"]);

        // The chord a field knows itself is the keymap's while there is one, even for nothing.
        field.focus();
        let text = of::<TextField>(&field);
        text.set_value("abc".to_owned(), false);
        const A: i32 = 65;
        ui.key_pressed(A, 0, CTRL);
        assert_eq!(text.selection(), None);
        installed.unsubscribe();
        ui.key_pressed(A, 0, CTRL);
        assert_eq!(text.selection(), Some((0, 3)));
        ui.key_pressed(S, 0, CTRL);
        assert!(log.borrow().is_empty());
    }
}
