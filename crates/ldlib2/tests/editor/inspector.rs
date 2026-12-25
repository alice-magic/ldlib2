//! `DisabledPanelEditsScenario` — a panel that is off still hears clicks, and none of the ways its rows have to
//! set a value opens.
//!
//! Java's are in an `Inspector`. The one here has rows of its own, that have no menu and show a list as text:
//! that is written down in `configurator::ui`. So these are [`rows`], which have both.

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::configurator::accessors::{CollectionAccessor, IConfiguratorAccessor, ValueAccessor};
use ldlib2::configurator::core::{
    Binding, Configurable, ConfiguratorGroup, Editor, NumberEditor, NumberType,
};
use ldlib2::configurator::ui::{ConfiguratorRow, RowHooks, rows};
use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::text_field::TextField;
use ldlib2::gui::ui::style::values::Length;
use ldlib2::gui::ui::widget::{EventKind, Plain, UI, UIElement};
use ldlib2::uitest::{InputEvent, TestContext};
use serde_json::{Value, json};

use crate::desk::{Count, Done, leaves, of, scenario};

/// `Fields`, a row for each: a colour, a texture, a list and a number.
fn describe(object: &Rc<RefCell<Value>>, father: &mut ConfiguratorGroup) {
    let binding = |name: &'static str| {
        let (read, write) = (Rc::clone(object), Rc::clone(object));
        Binding::new(
            move || read.borrow()[name].clone(),
            move |value| write.borrow_mut()[name] = value,
        )
    };
    let number = |kind| Editor::Number(NumberEditor::new(kind, None));
    let color = ValueAccessor::widget(json!(-1), Editor::Color);
    let texture = ValueAccessor::widget(json!(""), Editor::Texture);
    let float = ValueAccessor::widget(json!(0.0), number(NumberType::Float));
    let child = ValueAccessor::widget(json!(0), number(NumberType::Integer));
    let list = CollectionAccessor {
        child: Some(Rc::new(child)),
        is_set: false,
    };
    let open = Configurable {
        collapse: false,
        ..Configurable::default()
    };
    father.add(color.create("color", binding("color"), &open));
    father.add(texture.create("texture", binding("texture"), &open));
    father.add(list.create("list", binding("list"), &open));
    father.add(float.create("number", binding("number"), &open));
}

struct Bench {
    fields: Rc<RefCell<Value>>,
    panel: UIElement,
    search: UIElement,
}

impl Bench {
    /// The row of that name. Those in the list are called otherwise.
    #[track_caller]
    fn row(&self, name: &str) -> UIElement {
        let rows = self.panel.select("configurator").into_iter();
        let mut rows = rows.filter(|row| of::<ConfiguratorRow>(row).description().name == name);
        rows.next().expect("such a row")
    }

    fn get(&self, name: &str) -> Value {
        self.fields.borrow()[name].clone()
    }

    /// Presses a button on the middle of something, whatever is there: a disabled one is no target.
    fn press(&self, t: &mut TestContext, element: &UIElement, button: i32) -> Done {
        let at = element.position() + element.size() / 2.0;
        for event in [
            InputEvent::Move(at),
            InputEvent::Press(button),
            InputEvent::Release(button),
        ] {
            t.deliver(event)?;
        }
        t.frames(10)
    }

    fn pull(&self, t: &mut TestContext, way: [Vec2; 3]) -> Done {
        t.deliver(InputEvent::Move(way[0]))?;
        t.deliver(InputEvent::Press(0))?;
        for at in way {
            t.deliver(InputEvent::Move(at))?;
            t.frame()?;
        }
        t.deliver(InputEvent::Release(0))?;
        t.frames(10)
    }

    /// Escapes from whatever is open.
    fn close_all(&self, t: &mut TestContext) -> Done {
        let ui = t.require_ui()?;
        for menu in ui.select("menu") {
            of::<Menu>(&menu).close();
        }
        for dialog in ui.select("dialog") {
            of::<Dialog>(&dialog).close();
        }
        let open = ui
            .root()
            .children()
            .into_iter()
            .filter(|own| *own != self.panel);
        open.for_each(|own| {
            own.remove_self();
        });
        ui.request_focus(None);
        t.frames(3)
    }

    /// `attempts` — each of them, and that it does something only while the panel is on.
    fn attempt(&self, t: &mut TestContext, is_on: bool) -> Done {
        let what = |name: &str| format!("{name}: {is_on}");
        let root = t.require_ui()?.root().clone();
        // Whatever opens is beside the panel, over all of it.
        let opened = || root.children().len() > 1;
        for name in ["color", "texture"] {
            let row = self.row(name);
            let swatch = of::<ConfiguratorRow>(&row).inline.children()[0].clone();
            self.press(t, &swatch, 0)?;
            t.check_equals(
                &what(&format!("something opens for the {name}")),
                is_on,
                opened(),
            );
            self.close_all(t)?;
        }

        let label = of::<ConfiguratorRow>(&self.row("texture")).label.clone();
        self.press(t, &label, 1)?;
        for name in ["menu.paste", "menu.remove"] {
            let offered = leaves(t, name).len();
            t.check_equals(&what(name), usize::from(is_on), offered);
        }
        self.close_all(t)?;

        let before = self.get("list");
        let list = self.row("list");
        let items = list.select(".__array-configurator_item__");
        t.require("it has three", items.len() == 3)?;
        let (handle, last) = (items[0].children()[0].clone(), &items[2]);
        let from = handle.position() + handle.size() / 2.0;
        let end = last.position().y + last.size().y + 4.0;
        self.pull(
            t,
            [from, from + Vec2::new(0.0, 3.0), Vec2::new(from.x, end)],
        )?;
        t.check_equals(
            &what("the list has another order"),
            is_on,
            self.get("list") != before,
        );

        self.press(t, &self.search, 0)?;
        t.check_equals(
            &what("the search opens"),
            is_on,
            of::<Selector>(&self.search).is_open(),
        );
        self.close_all(t)?;

        let before = self.get("number");
        let field = self.row("number").select("text-field").remove(0);
        t.require("it is a field", field.widget::<TextField>().is_some())?;
        let from = field.position() + field.size() / 2.0;
        self.pull(t, [from, from + Vec2::X * 3.0, from + Vec2::X * 40.0])?;
        t.check_equals(
            &what("the number is dragged"),
            is_on,
            self.get("number") != before,
        );
        self.close_all(t)
    }
}

/// `DisabledPanelEditsScenario`.
#[test]
fn disabled_panel_edits() {
    scenario("disabled_panel_edits", |t| {
        let kit = t.stage.tools.clone();
        t.game.clipboard.replace("#ff0000ff".to_owned());
        let fields =
            json!({ "color": -65536, "texture": "#ff00ff00", "list": [1, 2, 3], "number": 1.0 });
        let fields = Rc::new(RefCell::new(fields));
        let mut father = ConfiguratorGroup::default();
        describe(&fields, &mut father);
        let search = kit.element(Selector::search(&kit));
        search.layout().width(Length::Percent(100.0)).height(14.0);
        let panel = kit.element(Plain);
        panel.layout().width(220.0).height(Length::Percent(100.0));
        for row in rows(&kit, &father.configurators, &RowHooks::default()) {
            panel.add_child(&row);
        }
        panel.add_child(&search);
        let presses = Count::default();
        let counted = Rc::clone(&presses);
        let _heard = panel.on_capture(EventKind::MouseDown, move |_| {
            counted.set(counted.get() + 1)
        });
        let root = kit.element(Plain);
        root.layout()
            .width(Length::Percent(100.0))
            .height(Length::Percent(100.0));
        root.add_child(&panel);
        t.open("rows and a search in one panel", UI::new(root, Vec::new()))?;
        t.frames(5)?;

        let bench = Bench {
            fields,
            panel,
            search,
        };
        bench.attempt(t, true)?;
        bench.panel.set_active(false);
        presses.set(0);
        bench.attempt(t, false)?;
        t.check("the panel heard of it all the same", presses.get() > 0);
        Ok(())
    });
}
