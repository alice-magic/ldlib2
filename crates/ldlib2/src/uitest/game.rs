//! The game a scenario runs in, and what it makes elements with.
//!
//! In Java that is Minecraft itself, with a clipboard of its own for as long as the run lasts, so that a
//! paste does not take what the user copied elsewhere. [`HarnessGame`] is the [`Game`] with no Minecraft
//! behind it, and one that is always the same: a character is six wide, whatever it is.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json, to_value};

use super::report::Failure;
use crate::editor::keymap::page::KeyChordField;
use crate::gui::ui::elements::color::ColorSelector;
use crate::gui::ui::elements::container::Tab;
use crate::gui::ui::elements::controls::{BindableValue, Button, Switch, Toggle};
use crate::gui::ui::elements::range::{ProgressBar, RangeBar};
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::stacks::{FluidSlot, ItemSlot};
use crate::gui::ui::elements::tag_editor::StructuredTagEditor;
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::elements::text_area::TextArea;
use crate::gui::ui::elements::text_field::{TagField, TextField};
use crate::gui::ui::elements::{Bindable, Game, Toolkit};
use crate::gui::ui::style::engine::StylesheetManager;
use crate::gui::ui::style::properties::PropertyRegistry;
use crate::gui::ui::util::UISound;
use crate::gui::ui::widget::{ElementRegistry, UI, UIElement, XmlLoader};
use crate::utils::text::Localization;
use crate::utils::xml::{Element, TextStyle};

/// How wide a character is, and how much wider when it is bold.
const CHARACTER: f32 = 6.0;
const BOLD: f32 = 1.0;

/// `PrivateClipboard`, a font and a language. A clone is the same game.
#[derive(Clone)]
pub struct HarnessGame {
    /// `Window.getGuiScale`. A scenario has the one it is [run at](super::ScenarioOptions::gui_scale).
    pub gui_scale: f32,
    /// What was copied last.
    pub clipboard: Rc<RefCell<String>>,
    /// Every sound that was played, the first of them first.
    pub sounds: Rc<RefCell<Vec<UISound>>>,
    /// The translations. Empty at first, so that a text is its key.
    pub language: Rc<RefCell<Rc<Localization>>>,
}

impl Default for HarnessGame {
    fn default() -> Self {
        Self {
            gui_scale: 1.0,
            clipboard: Rc::default(),
            sounds: Rc::default(),
            language: Rc::default(),
        }
    }
}

impl Game for HarnessGame {
    fn gui_scale(&self) -> f32 {
        self.gui_scale
    }

    fn text_width(&self, text: &str, style: &TextStyle) -> f32 {
        let bold = if style.bold == Some(true) { BOLD } else { 0.0 };
        text.chars().count() as f32 * (CHARACTER + bold)
    }

    fn localization(&self) -> Rc<Localization> {
        Rc::clone(&self.language.borrow())
    }

    fn clipboard(&self) -> String {
        self.clipboard.borrow().clone()
    }

    fn set_clipboard(&self, text: &str) {
        self.clipboard.replace(text.to_owned());
    }

    fn play_sound(&self, sound: UISound) {
        self.sounds.borrow_mut().push(sound);
    }
}

/// Reads the value of an element, if it is of the kind this is for.
type Reader = Box<dyn Fn(&UIElement) -> Option<Value>>;

/// What there is to make a UI of: the elements of this crate, in a game. A scenario has
/// [one](super::TestContext::stage) with a [`HarnessGame`], and may put one with a game of its own there
/// before it opens anything.
pub struct Stage {
    /// To make elements in code with.
    pub tools: Toolkit,
    /// To make them by name with. Those of another crate are added here.
    pub elements: ElementRegistry,
    /// The stylesheets a file can name.
    pub sheets: StylesheetManager,
    readers: Vec<Reader>,
}

impl Stage {
    /// One in `game`.
    pub fn new(game: impl Game + 'static) -> Self {
        let properties = Rc::new(PropertyRegistry::with_builtins());
        let tools = Toolkit::new(&properties, game);
        let mut elements = ElementRegistry::new(properties);
        tools.register(&mut elements);
        Self {
            tools,
            elements,
            sheets: StylesheetManager::default(),
            readers: Vec::new(),
        }
    }

    /// `UI.of(xml)` — a file with a `<root>` in it.
    ///
    /// # Errors
    ///
    /// When it is not XML.
    pub fn load(&self, xml: &str) -> Result<UI, Failure> {
        let document = Element::parse(xml).ok_or_else(|| Failure::new("The UI is not XML"))?;
        let loader = XmlLoader {
            elements: &self.elements,
            sheets: &self.sheets,
        };
        Ok(UI::from_xml(&document, &loader))
    }

    /// `Texts.register` — says how to read the value of a widget this crate does not have, for
    /// [`Self::value`] and [`Self::text`]. The last one added is asked first. Java finds a
    /// `BindableUIElement` by its class; what has a value is declared here.
    pub fn read_with(&mut self, read: impl Fn(&UIElement) -> Option<Value> + 'static) {
        self.readers.push(Box::new(read));
    }

    /// `Texts.valueOf` — the value of an element that has one. That of a text is what it says.
    pub fn value(&self, element: &UIElement) -> Option<Value> {
        let own = self.readers.iter().rev().find_map(|read| read(element));
        own.or_else(|| self.said(element).map(Value::String))
            .or_else(|| BUILT_IN.iter().find_map(|read| read(element)))
    }

    /// What a [`TextElement`] says, translated.
    fn said(&self, element: &UIElement) -> Option<String> {
        let text = element.widget::<TextElement>()?.value();
        let runs = text.resolve(&self.tools.game.localization(), "");
        Some(runs.into_iter().map(|(run, _)| run).collect())
    }

    /// `Texts.of` — what an element says, as somebody looking at it would put it: a button its caption, one
    /// with a value that, and a box around a text the text. Empty for one that says nothing.
    pub fn text(&self, element: &UIElement) -> String {
        if let Some(button) = element.widget::<Button>() {
            return self.said(&button.text).unwrap_or_default();
        }
        if let Some(value) = self.value(element) {
            return shown(&value);
        }
        let children = element.children();
        let said = children.iter().find_map(|child| self.said(child));
        said.unwrap_or_default()
    }
}

/// `String.valueOf`. Several lines are one text.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(lines) if lines.iter().all(Value::is_string) => {
            let lines: Vec<_> = lines.iter().filter_map(Value::as_str).collect();
            lines.join("\n")
        }
        other => other.to_string(),
    }
}

/// The value of a `W`.
fn read<W: Bindable<Value: serde::Serialize>>(element: &UIElement) -> Option<Value> {
    to_value(element.widget::<W>()?.value()).ok()
}

fn read_fluid(element: &UIElement) -> Option<Value> {
    let fluid = element.widget::<FluidSlot>()?.value();
    Some(fluid.map_or(
        Value::Null,
        |fluid| json!({ "id": fluid.id, "amount": fluid.amount }),
    ))
}

/// Every widget of this crate with a value somebody may ask for.
const BUILT_IN: [fn(&UIElement) -> Option<Value>; 15] = [
    read::<TextField>,
    read::<TextArea>,
    read::<Toggle>,
    read::<Switch>,
    read::<Tab>,
    read::<RangeBar>,
    read::<ProgressBar>,
    read::<Selector>,
    read::<ColorSelector>,
    read::<BindableValue>,
    read::<TagField>,
    read::<StructuredTagEditor>,
    read::<ItemSlot>,
    read_fluid,
    read::<KeyChordField>,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::elements::text::Text;
    use crate::gui::ui::widget::{Plain, Widget};
    use crate::utils::data::ItemStack;

    #[test]
    fn an_element_says_what_is_seen_of_it() {
        let game = HarnessGame::default();
        let stage = Stage::new(game.clone());
        let tools = &stage.tools;

        let button = tools.element(Button::new(tools));
        button.widget::<Button>().unwrap().set_text("menu.quit");
        assert_eq!(stage.text(&button), "menu.quit");
        let mut language = Localization::default();
        language.append([("menu.quit".to_owned(), "Quit".to_owned())]);
        game.language.replace(Rc::new(language));
        assert_eq!(stage.text(&button), "Quit");
        assert_eq!(stage.value(&button), None);

        let label = tools.element(TextElement::new(tools));
        let runs = Text([Text::literal("a").0, Text::literal("b").0].concat());
        label.widget::<TextElement>().unwrap().set_text(runs);
        assert_eq!(stage.text(&label), "ab");
        assert_eq!(stage.value(&label), Some(json!("ab")));

        let around = tools.element(Plain);
        assert_eq!(stage.text(&around), "");
        around.add_child(&label);
        assert_eq!(stage.text(&around), "ab");
        assert_eq!(stage.value(&around), None);
    }

    #[test]
    fn values_are_json() {
        let stage = Stage::new(());
        let tools = &stage.tools;
        let area = tools.element(TextArea::new(tools));
        let lines = vec!["one".to_owned(), "two".to_owned()];
        area.widget::<TextArea>().unwrap().set_value(lines, true);
        assert_eq!(stage.value(&area), Some(json!(["one", "two"])));
        assert_eq!(stage.text(&area), "one\ntwo");

        let slot = tools.element(ItemSlot::new(tools));
        assert_eq!(stage.text(&slot), "");
        let stack = ItemStack::of("minecraft:stone", 3);
        slot.widget::<ItemSlot>()
            .unwrap()
            .set_value(Some(stack), true);
        assert_eq!(stage.value(&slot).unwrap()["count"], 3);

        let toggle = tools.element(Toggle::new(tools));
        assert_eq!(stage.text(&toggle), "false");
    }

    #[test]
    fn another_crate_says_how_its_widgets_are_read() {
        struct Dial(i32);
        impl Widget for Dial {
            fn element_name(&self) -> &str {
                "dial"
            }
        }
        let mut stage = Stage::new(());
        let dial = stage.tools.element(Dial(7));
        assert_eq!(stage.value(&dial), None);
        stage.read_with(|element| Some(json!(element.widget::<Dial>()?.0)));
        assert_eq!(stage.text(&dial), "7");
    }

    #[test]
    fn a_ui_is_read_from_a_file_or_refused() {
        let stage = Stage::new(());
        let ui = stage
            .load(r#"<ui><root><button id="go"/></root></ui>"#)
            .unwrap();
        assert!(ui.root.find("go").is_some());
        assert!(stage.load("<ui").is_err());
    }
}
