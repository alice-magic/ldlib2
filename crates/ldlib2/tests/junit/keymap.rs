//! `KeymapTest` — which action a chord reaches when several want it, and what happens to a binding that somebody
//! changed.
//!
//! Java's test answers for the editor: its context says what has the focus and is asked by class. A
//! [`KeymapContext`] here is of elements, so the two panels are elements, of two classes.
//!
//! Not repeated from `editor::keymap`: that a chord reaches its action and an unbound one none, that the later of
//! two alike goes first, that an action in place of another is not taken away with it, that a binding which is the
//! default again is no override and that a reset brings it back, and that chords in conflict are listed.

use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::editor::keymap::{
    Bindings, EditorAction, KeyChord, KeyContext, Keymap, KeymapContext, Overrides, conflicts_with,
};
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::widget::Widget;
use ldlib2::uitest::Stage;

pub const SAVE: &str = "ldlib2:editor.save";
const DELETE_NODE: &str = "ldlib2:graph.delete";
const DELETE_FILE: &str = "ldlib2:browser.delete";
const S: i32 = 83;
const F2: i32 = 291;
const F6: i32 = 295;
const W: i32 = 87;

struct GraphPanel;
struct BrowserPanel;

impl Widget for GraphPanel {
    fn element_name(&self) -> &str {
        "graph-panel"
    }
}

impl Widget for BrowserPanel {
    fn element_name(&self) -> &str {
        "browser-panel"
    }
}

type Log = Rc<RefCell<Vec<&'static str>>>;

fn action(id: &'static str, chord: KeyChord, when: KeyContext, log: &Log) -> EditorAction {
    let log = Rc::clone(log);
    EditorAction {
        defaults: Bindings::of(chord),
        when,
        ..EditorAction::new(id, move |_| {
            log.borrow_mut().push(id);
            true
        })
    }
}

fn pressed(chord: KeyChord) -> KeymapContext {
    KeymapContext {
        chord,
        ..KeymapContext::default()
    }
}

/// `focusedOn`.
fn pressed_in(chord: KeyChord, panel: impl Widget) -> KeymapContext {
    KeymapContext {
        focused: Some(Stage::new(()).tools.element(panel)),
        ..pressed(chord)
    }
}

/// `theMoreSpecificContextWins` and `anActionOutOfContextStandsAsideForTheGlobalOne`.
#[test]
fn one_key_does_what_the_focused_panel_has_for_it() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let delete = KeyChord::key(keys::DELETE);
    let in_graph = KeyContext::focus_within::<GraphPanel>();
    let in_browser = KeyContext::focus_within::<BrowserPanel>();
    let _panels = keymap.register_all([
        action(DELETE_NODE, delete, in_graph, &log),
        action(DELETE_FILE, delete, in_browser, &log),
    ]);
    keymap.dispatch(&pressed_in(delete, BrowserPanel));
    keymap.dispatch(&pressed_in(delete, GraphPanel));
    assert_eq!(log.take(), [DELETE_FILE, DELETE_NODE]);
    assert!(keymap.dispatch(&pressed(delete)).is_none());

    // The last that came, and still behind what is about the panel.
    let _anywhere = keymap.register(action(SAVE, delete, KeyContext::global(), &log));
    keymap.dispatch(&pressed(delete));
    keymap.dispatch(&pressed_in(delete, GraphPanel));
    assert_eq!(log.take(), [SAVE, DELETE_NODE]);
}

/// `aHandlerThatDeclinesPassesTheChordOn`: the panel has the focus, and nothing to delete.
#[test]
fn an_action_that_does_nothing_passes_the_chord_on() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let delete = KeyChord::key(keys::DELETE);
    let _all = keymap.register_all([
        EditorAction {
            defaults: Bindings::of(delete),
            when: KeyContext::focus_within::<GraphPanel>(),
            ..EditorAction::new(DELETE_NODE, |_| false)
        },
        action(DELETE_FILE, delete, KeyContext::global(), &log),
    ]);
    let ran = keymap.dispatch(&pressed_in(delete, GraphPanel)).unwrap();
    assert_eq!((&*ran.id, log.take()), (DELETE_FILE, vec![DELETE_FILE]));
}

/// `priorityThenRegistrationOrderBreakTheTie`, the half with a priority.
#[test]
fn a_priority_goes_before_whoever_came_last() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let save = KeyChord::ctrl(S);
    let _all = keymap.register_all([
        EditorAction {
            priority: 10,
            ..action(SAVE, save, KeyContext::global(), &log)
        },
        action(DELETE_FILE, save, KeyContext::global(), &log),
    ]);
    assert_eq!(keymap.dispatch(&pressed(save)).unwrap().id, SAVE);
}

/// `registeringTheSameIdReplacesTheEarlierAction`: that one does not run as well.
#[test]
fn an_action_in_place_of_another_runs_once() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let save = KeyChord::ctrl(S);
    let _both =
        keymap.register_all([(); 2].map(|()| action(SAVE, save, KeyContext::global(), &log)));
    keymap.dispatch(&pressed(save));
    assert_eq!((keymap.actions().len(), log.take()), (1, vec![SAVE]));
}

/// `rebindingMovesTheActionToTheNewChord` and `clearingABindingLeavesTheActionUnreachableButListed`.
#[test]
fn a_binding_can_be_two_chords_or_none() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let save = KeyChord::ctrl(S);
    let _save = keymap.register(action(SAVE, save, KeyContext::global(), &log));
    let (primary, secondary) = (KeyChord::ctrl(W), KeyChord::key(F2));
    keymap.set_bindings(SAVE, Bindings { primary, secondary });
    let runs = |chord| keymap.dispatch(&pressed(chord)).is_some();
    assert_eq!([save, primary, secondary].map(runs), [false, true, true]);

    keymap.set_bindings(SAVE, Bindings::default());
    assert_eq!([save, primary, secondary].map(runs), [false; 3]);
    assert_eq!(keymap.bindings_of(SAVE), Bindings::default());
    assert_eq!(keymap.actions().len(), 1);
    assert!(keymap.is_overridden(SAVE), "to have none is a choice");
}

/// `overridesForUnknownActionsSurvive`, as from a file that another editor wrote.
#[test]
fn the_bindings_of_another_editor_are_kept() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let _save = keymap.register(action(SAVE, KeyChord::ctrl(S), KeyContext::global(), &log));
    let other = "othermod:editor.thing";
    let theirs = Bindings::of(KeyChord::key(F6));
    keymap.set_overrides(Overrides::from([(other.to_owned(), theirs)]));
    assert_eq!(keymap.bindings_of(other), theirs);
    assert_eq!(keymap.overrides().get(other), Some(&theirs));
}

/// `conflictsAreReportedRatherThanPrevented`, for one action.
#[test]
fn an_action_is_in_conflict_with_the_others_only() {
    let (keymap, log) = (Keymap::default(), Log::default());
    let (delete, save) = (KeyChord::key(keys::DELETE), KeyChord::ctrl(S));
    let _all = keymap.register_all([
        action(DELETE_NODE, delete, KeyContext::global(), &log),
        action(DELETE_FILE, delete, KeyContext::global(), &log),
        action(SAVE, save, KeyContext::global(), &log),
    ]);
    let others = |id: &str, chord| {
        let bindings = |action: &EditorAction| keymap.bindings_of(&action.id);
        let others = conflicts_with(&keymap.actions(), bindings, id, chord);
        others.iter().map(|own| own.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(others(DELETE_FILE, delete), [DELETE_NODE]);
    assert_eq!(others(SAVE, save), [""; 0]);
}
