//! `test/ui/TestUIEvent`, `TestSelectorInitialValue`, `TestContainerInput`, `TestSync` and `TestMCP`, and
//! what `SelectorInitialValueScenario`, `ContainerInputScenario` and `SnakeHudScenario` do to them.
//!
//! In Java most of them are menus: there is one on the server as well, and `DataBindingBuilder` keeps the
//! two the same. These are about what the widgets make of a value and not of how it gets there, so where it
//! came from the server it comes from [`bind_source`] here. The way is [`ldlib2::gui::sync`]'s, and tested there.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::gui::ui::elements::controls::{BindableValue, Button};
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::stacks::ItemSlot;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::elements::{Bindable, bind_source};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::gui::ui::widget::{Drag, EventKind, Modifiers, ModularUI, UI, UIElement};
use ldlib2::uitest::{Failure, TestContext};
use ldlib2::utils::data::ItemStack;
use ldlib2::utils::rng::Rng;
use serde_json::{Value, json};
use taffy::Position;

use crate::{of, pass, value};

fn say(element: &UIElement, text: &str) {
    of::<TextElement>(element).set_text(Text::literal(text));
}

/// `createTarget` — says what happens to it, and is carried from one box to the other. A drag begins when the
/// pointer leaves it with the button down.
fn make_target(target: &UIElement, boxes: [&UIElement; 2]) {
    for (kind, text) in [
        (EventKind::Click, "click"),
        (EventKind::DoubleClick, "double click"),
        (EventKind::MouseEnter, "mouse enter"),
    ] {
        target.on(kind, move |event| say(&event.current, text));
    }
    target.on(EventKind::MouseWheel, |event| {
        let way = if event.delta.y > 0.0 { "up" } else { "down" };
        say(&event.current, &format!("wheel {way}"));
    });
    let is_down = Rc::new(Cell::new(false));
    for (kind, down) in [(EventKind::MouseDown, true), (EventKind::MouseUp, false)] {
        let is_down = Rc::clone(&is_down);
        target.on(kind, move |_| is_down.set(down));
    }
    target.on(EventKind::MouseLeave, move |event| {
        say(&event.current, "mouse leave");
        if is_down.take() {
            event.current.start_drag(Drag::new((), Texture::default()));
            say(&event.current, "dragging");
        }
    });
    target.on(EventKind::DragSourceUpdate, |event| {
        let own = &event.current;
        let at = event.position - own.parent().unwrap().content_position() - own.size() / 2.0;
        own.layout()
            .position_type(Position::Absolute)
            .left(at.x)
            .top(at.y);
        say(own, "dragging");
    });
    let boxes = boxes.map(UIElement::downgrade);
    target.on(EventKind::DragEnd, move |event| {
        let own = &event.current;
        own.layout()
            .position_type(Position::Relative)
            .left(0.0)
            .top(0.0);
        let mut boxes = boxes.iter().filter_map(|holder| holder.upgrade());
        let parent = own.parent();
        if let Some(holder) = boxes
            .find(|holder| Some(holder.clone()) != parent && holder.is_mouse_over(event.position))
        {
            holder.add_child(own);
        }
    });
}

/// `TestUIEvent`.
#[test]
fn an_element_hears_what_happens_to_it_and_is_carried_over() {
    pass("ui_event", |t| {
        let holder = r#"style="width: 100%; height: 100%; overflow: hidden; gap-all: 2; flex-wrap: wrap; flex-direction: row""#;
        let target = |id| format!(r#"<text id="{id}" style="width: 65; height: 25"/>"#);
        let ui = t.stage.load(&format!(
            r#"<ui><root style="width: 300; height: 150"><split-view-horizontal>
                <first><element id="left" {holder}>{}{}</element></first>
                <second><element id="right" {holder}>{}</element></second></split-view-horizontal></root></ui>"#,
            target("one"), target("two"), target("three")
        ))?;
        let find = |id: &str| ui.root.find(id).unwrap();
        let (left, right) = (find("left"), find("right"));
        for id in ["one", "two", "three"] {
            make_target(&find(id), [&left, &right]);
        }
        t.open("ui_event", ui)?;
        t.hover("#one")?;
        t.check_text("#one", "mouse enter");
        t.click("#one")?;
        t.check_text("#one", "click");
        t.wait_ms(500)?;
        t.double_click("#one")?;
        t.check_text("#one", "double click");
        for (by, text) in [(1.0, "wheel up"), (-1.0, "wheel down")] {
            t.scroll("#one", by)?;
            t.check_text("#one", text);
        }
        t.hover("#two")?;
        t.check_text("#one", "mouse leave");
        t.check_text("#two", "mouse enter");

        let one = t.el("#one")?;
        t.check("it is in the left one", one.parent() == Some(left.clone()));
        t.drag(
            "#one",
            right.position() + right.size() * Vec2::new(0.5, 0.8),
        )?;
        t.check(
            "and now in the right one",
            one.parent() == Some(right.clone()),
        );
        t.check(
            "in line with what was there",
            one.position().y == t.el("#three")?.position().y,
        );
        t.check(
            "nothing is dragged any more",
            !t.require_ui()?.is_dragging(),
        );
        t.click("#one")?;
        t.check_text("#one", "click");
        Ok(())
    });
}

/// `SelectorInitialValueScenario` — a selector that is only bound, and one that was given its candidates and
/// a value first, in a view as large as its content. The label is as wide as the preview, though the view is
/// laid out twice.
#[test]
fn a_selector_shows_its_initial_value() {
    pass("selector_initial_value", |t| {
        let ui = t.stage.load(
            r#"<ui><root><scroller-view id="view" style="scroller-view-mode: vertical; adaptive-width: true; adaptive-height: true">
                <button text="Edit -&gt;"/><selector id="bind_only"/><selector id="preset"/><button text="Delete"/><label>Tag: minecraft:logs</label>
            </scroller-view></root></ui>"#,
        )?;
        let view = ui.root.find("view").unwrap();
        let inner = &of::<ldlib2::gui::ui::elements::scroll::ScrollerView>(&view).container;
        inner
            .layout()
            .gap_all(5.0)
            .padding_all(7.0)
            .max_height(200.0)
            .max_width(400.0)
            .min_width(100.0);
        let mode = Rc::new(RefCell::new(json!("ORDERED")));
        let (bind_only, preset) = (
            ui.root.find("bind_only").unwrap(),
            ui.root.find("preset").unwrap(),
        );
        let candidates = ["BOTH", "RANDOM", "ORDERED"].map(Value::from);
        of::<Selector>(&preset)
            .set_candidates(candidates)
            .set_value(json!("ORDERED"), true);
        for element in [&bind_only, &preset] {
            let source = Rc::clone(&mode);
            bind_source::<Selector>(element, move || source.borrow().clone()).unwrap();
        }
        t.open("selectors", ui)?;
        t.frames(5)?;
        for (name, element) in [("bind_only", &bind_only), ("preset", &preset)] {
            let selector = of::<Selector>(element);
            t.check_equals(name, json!("ORDERED"), selector.value());
            let label = selector.preview.children().remove(0);
            t.check_equals(
                "its preview says it",
                "ORDERED".to_owned(),
                t.stage.text(&label),
            );
            let room = selector.preview.content_size().x;
            t.check("which has a width", room > 0.0);
            t.check(
                "and the label fills it",
                (label.size().x - room).abs() < 0.5,
            );
        }
        // What is behind it changes.
        mode.replace(json!("RANDOM"));
        t.wait_ticks(2)?;
        t.check_value("#bind_only", "RANDOM");
        t.check_value("#preset", "RANDOM");
        Ok(())
    });
}

/// `TestSync`, its two selectors — a value without a widget has the candidates, and hands on what it is told.
/// What told it was the server.
#[test]
fn a_value_without_a_widget_hands_on_what_it_is_told() {
    pass("ui_sync: candidates", |t| {
        let ui = t.stage.load(r#"<ui><root style="width: 100"><selector id="selector"/><bindable-value id="candidates"/></root></ui>"#)?;
        let (selector, hidden) = (
            ui.root.find("selector").unwrap(),
            ui.root.find("candidates").unwrap(),
        );
        let told = selector.downgrade();
        let _told = of::<BindableValue>(&hidden).on_change(move |list| {
            if let (Some(selector), Some(list)) = (told.upgrade(), list.as_array()) {
                of::<Selector>(&selector).set_candidates(list.iter().cloned());
            }
        });
        let server = Rc::new(RefCell::new(json!(["a", "b", "c", "d"])));
        let source = Rc::clone(&server);
        bind_source::<BindableValue>(&hidden, move || source.borrow().clone()).unwrap();
        t.open("ui_sync", ui)?;
        t.check_equals(
            "it takes no room",
            Vec2::ZERO,
            Vec2::new(0.0, hidden.size().y),
        );
        t.check_equals("all four", 4, of::<Selector>(&selector).candidates().len());
        server.replace(json!(["e"]));
        t.wait_ticks(2)?;
        t.click("#selector")?;
        let list = of::<Selector>(&selector).dialog.clone();
        let entry = list
            .flatten()
            .into_iter()
            .find(|part| t.stage.text(part) == "e");
        t.click(&entry.ok_or_else(|| Failure::new("The new candidate is not there"))?)?;
        t.check_value("#selector", "e");
        Ok(())
    });
}

/// What `ModularUIContainerScreen` does with a press: what the UI does not take goes to the slot it is on, and
/// one outside of the container throws the stack that is carried.
struct Container {
    slots: [RefCell<Option<ItemStack>>; 2],
    carried: RefCell<Option<ItemStack>>,
}

impl Container {
    fn press(&self, ui: &ModularUI, at: Vec2) {
        ui.mouse_pressed(at, 0);
        let hit = ui.hit_test(at);
        let slot = hit
            .iter()
            .flat_map(UIElement::ancestors)
            .find(|own| own.widget::<ItemSlot>().is_some());
        let index = slot.and_then(|slot| {
            ["source", "target"]
                .iter()
                .position(|id| *slot.id() == **id)
        });
        if let Some(index) = index {
            self.slots[index].swap(&self.carried);
        } else if hit.is_none() {
            self.carried.take();
        }
    }
}

/// `ContainerInputScenario`. The container is `160 x 60`, and a button and a panel of the UI are left of it. A
/// press on either is no press outside, whether anything listens to it or not.
#[test]
fn a_press_on_a_part_outside_the_container_is_not_outside() {
    pass("container_input", |t| {
        let outside = "position: absolute; left: -70; width: 60; height: 20";
        let ui = t.stage.load(&format!(
            r#"<ui><root id="root" style="width: 160; height: 60; padding-all: 5; gap-all: 4; flex-direction: row">
                <item-slot id="source"/><item-slot id="target"/>
                <button id="outside" style="{outside}; top: 0"/><element id="outside_panel" style="{outside}; top: 30"/></root></ui>"#
        ))?;
        let diamonds = ItemStack {
            count: 3,
            ..serde_json::from_value(json!({"id": "minecraft:diamond", "count": 1})).unwrap()
        };
        let container = Rc::new(Container {
            slots: [RefCell::new(Some(diamonds.clone())), RefCell::default()],
            carried: RefCell::default(),
        });
        for (index, id) in ["source", "target"].into_iter().enumerate() {
            let own = Rc::clone(&container);
            bind_source::<ItemSlot>(&ui.root.find(id).unwrap(), move || {
                own.slots[index].borrow().clone()
            })
            .unwrap();
        }
        let clicks = Rc::new(Cell::new(0));
        let heard = Rc::clone(&clicks);
        of::<Button>(&ui.root.find("outside").unwrap())
            .on_click(move |_| heard.set(heard.get() + 1));
        t.open("ui_container_input", ui)?;
        let ui = t.require_ui()?;
        let press = |t: &mut TestContext, id: &str| {
            let element = t.el(id)?;
            container.press(&ui, element.position() + element.size() / 2.0);
            t.wait_ticks(2)
        };
        t.check_equals(
            "the diamonds are there",
            Some(diamonds.clone()),
            value::<ItemSlot>(&t.el("#source")?),
        );
        press(t, "#source")?;
        t.check_equals(
            "they are carried",
            Some(diamonds.clone()),
            container.carried.borrow().clone(),
        );
        t.check_equals(
            "and shown to be gone",
            None,
            value::<ItemSlot>(&t.el("#source")?),
        );
        press(t, "#outside")?;
        t.check_equals("the button ran", 1, clicks.get());
        t.check_equals(
            "and they are carried",
            Some(diamonds.clone()),
            container.carried.borrow().clone(),
        );
        press(t, "#outside_panel")?;
        t.check_equals(
            "nor does a panel throw them",
            Some(diamonds.clone()),
            container.carried.borrow().clone(),
        );
        press(t, "#target")?;
        t.check_equals(
            "they landed",
            Some(diamonds.clone()),
            value::<ItemSlot>(&t.el("#target")?),
        );
        t.check_equals(
            "nothing is carried",
            None,
            container.carried.borrow().clone(),
        );
        press(t, "#target")?;
        container.press(&ui, Vec2::splat(2.0));
        t.check_equals(
            "outside of all of it they are thrown",
            None,
            container.carried.borrow().clone(),
        );
        t.wait_ticks(2)?;
        for id in ["#source", "#target"] {
            t.check_equals(id, None, value::<ItemSlot>(&t.el(id)?));
        }
        Ok(())
    });
}

// ---- the snake ----

const BOARD: i32 = 20;
/// Ticks between two steps.
const STEP_INTERVAL: u32 = 6;

struct Snake {
    body: VecDeque<(i32, i32)>,
    direction: (i32, i32),
    next: (i32, i32),
    food: (i32, i32),
    score: u32,
    ticks: u32,
    is_alive: bool,
    rng: Rng,
}

impl Snake {
    fn new(seed: u64) -> Self {
        let mut snake = Self {
            body: VecDeque::from([(11, 10), (10, 10), (9, 10)]),
            direction: (1, 0),
            next: (1, 0),
            food: (0, 0),
            score: 0,
            ticks: 0,
            is_alive: true,
            rng: Rng::from_seed(seed),
        };
        snake.spawn_food();
        snake
    }

    fn spawn_food(&mut self) {
        let cells = (0..BOARD).flat_map(|y| (0..BOARD).map(move |x| (x, y)));
        let free: Vec<_> = cells.filter(|cell| !self.body.contains(cell)).collect();
        self.food = free[self.rng.next_usize_below(free.len())];
    }

    fn turn(&mut self, key: i32) {
        let to = match key {
            keys::UP => (0, -1),
            keys::DOWN => (0, 1),
            keys::LEFT => (-1, 0),
            keys::RIGHT => (1, 0),
            _ => return,
        };
        if self.is_alive && to != (-self.direction.0, -self.direction.1) {
            self.next = to;
        }
    }

    fn tick(&mut self) {
        self.ticks += 1;
        if self.ticks < STEP_INTERVAL || !self.is_alive {
            return;
        }
        self.ticks = 0;
        self.direction = self.next;
        let head = (
            self.body[0].0 + self.direction.0,
            self.body[0].1 + self.direction.1,
        );
        let is_inside = (0..BOARD).contains(&head.0) && (0..BOARD).contains(&head.1);
        // Its tail moves out of the way.
        let hits = self
            .body
            .iter()
            .take(self.body.len() - 1)
            .any(|own| *own == head);
        if !is_inside || hits {
            self.is_alive = false;
            return;
        }
        self.body.push_front(head);
        if head == self.food {
            self.score += 1;
            self.spawn_food();
        } else {
            self.body.pop_back();
        }
    }
}

/// `renderBoard`.
fn render(root: &UIElement, snake: &Snake) {
    let texture = |color: u32| Texture::fill(color as i32);
    let mut colors = vec![0xff2a_2a2a_u32; (BOARD * BOARD) as usize];
    for (index, (x, y)) in snake.body.iter().enumerate() {
        colors[(y * BOARD + x) as usize] = if index == 0 { 0xff7c_ff7c } else { 0xff3a_a655 };
    }
    colors[(snake.food.1 * BOARD + snake.food.0) as usize] = 0xffff_5a5a;
    let rows = root.find("board").unwrap().children();
    let cells = rows.iter().flat_map(UIElement::children);
    for (cell, color) in cells.zip(colors) {
        cell.style().set_background(texture(color));
    }
    say(
        &root.find("score_label").unwrap(),
        &format!("Score: {}", snake.score),
    );
    let status = if snake.is_alive {
        "Running"
    } else {
        "Game Over"
    };
    say(
        &root.find("status_label").unwrap(),
        &format!("Status: {status}"),
    );
}

/// `TestMCP.createUI`.
fn snake_ui(t: &TestContext, snake: &Rc<RefCell<Snake>>) -> Result<UI, Failure> {
    let row = |y| {
        let cell = |x| format!(r#"<element id="cell_{x}_{y}" style="width: 7; height: 7"/>"#);
        let cells: String = (0..BOARD).map(cell).collect();
        format!(r#"<element style="width: 100%; height: 7; flex-direction: row">{cells}</element>"#)
    };
    let rows: String = (0..BOARD).map(row).collect();
    let ui = t.stage.load(&format!(
        r#"<ui><root id="root" focusable="true" style="width: 176; height: 194; padding-all: 8; gap-all: 6">
            <element id="hud" style="width: 100%; gap-all: 4">
                <element id="hud_top" style="width: 100%; flex-direction: row; gap-all: 6">
                    <label id="score_label" style="flex: 1"/><button id="restart_button" text="Restart" style="width: 70; height: 20"/></element>
                <element id="hud_bottom" style="width: 100%; flex-direction: row"><label id="status_label" style="flex: 1"/></element>
            </element>
            <element id="board" style="width: 142; height: 142; padding-all: 1">{rows}</element></root></ui>"#
    ))?;
    render(&ui.root, &snake.borrow());
    let game = Rc::clone(snake);
    ui.root
        .find("restart_button")
        .unwrap()
        .on(EventKind::MouseDown, move |event| {
            game.replace(Snake::new(2));
            let root = event.current.ui().unwrap().root().clone();
            render(&root, &game.borrow());
            root.focus();
        });
    let game = Rc::clone(snake);
    ui.root.on(EventKind::KeyDown, move |event| {
        game.borrow_mut().turn(event.key_code)
    });
    let game = Rc::clone(snake);
    ui.root.on(EventKind::Tick, move |event| {
        game.borrow_mut().tick();
        render(&event.current, &game.borrow());
    });
    Ok(ui)
}

/// `SnakeHudScenario` — selectors, bounds, hover, clicks, focus, keys and ticks, all in one small game.
#[test]
fn a_game_is_played_through_the_ui() {
    pass("snake_hud", |t| {
        let snake = Rc::new(RefCell::new(Snake::new(1)));
        t.open("mcp", snake_ui(t, &snake)?)?;
        t.check_exists("#hud_top");
        t.check_count("#board > *", 20);
        t.check_text_contains("#score_label", "Score:");
        t.check_text_contains("#status_label", "Running");
        let bounds = |t: &TestContext, id: &str| {
            Ok::<_, Failure>(ldlib2::uitest::target::bounds_of(&t.el(id)?))
        };
        let (origin, right, below) = (
            bounds(t, "#cell_0_0")?,
            bounds(t, "#cell_1_0")?,
            bounds(t, "#cell_0_1")?,
        );
        t.check_equals(
            "beside each other",
            origin.min + Vec2::new(7.0, 0.0),
            right.min,
        );
        t.check_equals("and below", origin.min + Vec2::new(0.0, 7.0), below.min);
        t.check_equals("square", Vec2::splat(7.0), origin.size());

        t.hover("#restart_button")?;
        t.check_hovered("#restart_button");
        t.check_class("#restart_button", "__hovered__");
        t.wait_ticks(12)?;
        t.check("it moves by itself", snake.borrow().body[0] != (11, 10));
        t.click("#restart_button")?;
        t.check_text("#score_label", "Score: 0");
        t.check_focused("#root");

        let start = snake.borrow().body[0];
        t.key(keys::UP, Modifiers::default())?;
        t.wait_ticks(8)?;
        t.check("it went up", snake.borrow().body[0].1 < start.1);
        t.key(keys::RIGHT, Modifiers::default())?;
        t.wait_ticks(8)?;
        t.check_text("#status_label", "Status: Running");
        t.check("and to the right", snake.borrow().direction == (1, 0));
        let cells = t.query("#board *")?.list();
        let mut textures: Vec<Texture> = Vec::new();
        for cell in &cells {
            let texture = cell.style().background();
            if !textures.contains(&texture) {
                textures.push(texture);
            }
        }
        t.check(
            "the board is drawn in more than one texture",
            textures.len() > 1,
        );

        t.wait_for_text("#status_label", "Status: Game Over")?;
        t.click("#restart_button")?;
        t.check_text("#status_label", "Status: Running");
        t.close()
    });
}
