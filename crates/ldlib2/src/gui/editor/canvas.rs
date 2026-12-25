//! `UICanvas` and `ModularUIPreview` — a UI in an element of another.
//!
//! [`UiCanvas`] runs one: what the pointer and the keyboard do in the element is handed on, so it can be tried.
//! [`UiPreview`] only shows one, and [`SelectionBox`] is over what is selected in it.
//!
//! The UI inside is drawn where the element has it and told of the pointer in its own space, so it does not know
//! that it is in anything. A HUD is as large as the game's screen, made smaller if it has to be, and has the
//! [game](GameFrame) behind it.
//!
//! # Deviations
//!
//! - A button that goes up outside of the canvas is up inside too. In Java the UI goes on as if it were held.
//! - The UI inside is worked out once in every frame of the one around, before that is drawn, and not while it is.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use glam::{Mat4, Vec2, Vec3};
use taffy::{FlexDirection, Position};

use super::EditorTools;
use crate::client::capture::GameFrame;
use crate::client::paint::Painting;
use crate::client::window::OUTSIDE;
use crate::gui::ui::elements::graph_view::GraphView;
use crate::gui::ui::elements::skin::{BLUE, BORDER, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::widget::{
    Drag, EventKind, ModularUI, Overrides, Plain, UI, UIElement, UIEvent, Widget,
};
use crate::math::Size;
use crate::nodegraph::gui::area::Area;
use crate::nodegraph::gui::debugger::Overlay;
use crate::syncdata::Subscription;

/// `editorName` — what the editor calls an element: `button#play`.
pub fn name_of(element: &UIElement) -> String {
    let (name, id) = (element.element_name(), element.id());
    if id.is_empty() {
        name.to_string()
    } else {
        format!("{name}#{id}")
    }
}

/// Calls `run` in every frame of the UI `element` is in, before it is drawn, whichever that is.
fn in_every_frame<W: Widget>(element: &UIElement, run: fn(&W, Instant)) {
    let frames: RefCell<Option<Subscription>> = RefCell::default();
    let own = element.downgrade();
    element.on(EventKind::UiChanged, move |event| {
        if let Some(mut before) = frames.take() {
            before.unsubscribe();
        }
        let own = own.clone();
        let next = event.current.ui().map(|ui| {
            ui.on_frame(move |now| {
                let own = own.upgrade();
                if let Some(widget) = own.as_ref().and_then(UIElement::widget::<W>) {
                    run(widget, now);
                }
            })
        });
        frames.replace(next);
    });
}

fn vec(size: Size) -> Vec2 {
    Vec2::new(size.width as f32, size.height as f32)
}

/// What is dragged from a canvas: nothing, but the pointer is heard of outside of it.
struct Held;

/// `UICanvas`. A widget.
pub struct UiCanvas {
    game: Rc<GameFrame>,
    own: Own,
    is_hud: Cell<bool>,
    /// `canvasModularUI`.
    ui: RefCell<Option<ModularUI>>,
    now: Cell<Option<Instant>>,
    /// The button that is down in the UI.
    pressed: Cell<Option<i32>>,
}

impl UiCanvas {
    /// `new UICanvas()`, with nothing in it.
    pub fn new(tools: &EditorTools) -> Self {
        Self {
            game: Rc::clone(&tools.game),
            own: Own::default(),
            is_hud: Cell::new(false),
            ui: RefCell::default(),
            now: Cell::new(None),
            pressed: Cell::new(None),
        }
    }

    /// `getCanvasModularUI`, and with it `isSimulating`.
    pub fn ui(&self) -> Option<ModularUI> {
        self.ui.borrow().clone()
    }

    /// `startSimulation` — runs this one, and has the keyboard go to it.
    pub fn start(&self, ui: UI, is_hud: bool, now: Instant) {
        self.stop();
        self.is_hud.set(is_hud);
        let ui = ModularUI::new(ui, now);
        self.ui.replace(Some(ui));
        self.now.set(Some(now));
        self.follow(now);
        if let Some(own) = self.own.get() {
            own.focus();
        }
    }

    /// `stopSimulation`.
    pub fn stop(&self) {
        self.pressed.set(None);
        if let Some(ui) = self.ui.take() {
            ui.close();
        }
    }

    /// How large its screen is, where that begins, and how much smaller it is drawn. `None` when there is no
    /// room.
    fn place(&self) -> Option<(Size, Vec2, f32)> {
        let own = self.own.get()?;
        let (at, room) = (own.content_position(), own.content_size());
        let screen = if self.is_hud.get() {
            self.game.screen()
        } else {
            Size::of(room.x as i32, room.y as i32)
        };
        if screen.width <= 0 || screen.height <= 0 || !room.cmpgt(Vec2::ZERO).all() {
            return None;
        }
        let scale = if self.is_hud.get() {
            (room / vec(screen)).min_element().min(1.0)
        } else {
            1.0
        };
        let free = if self.is_hud.get() {
            room - vec(screen) * scale
        } else {
            Vec2::ZERO
        };
        Some((screen, at + free / 2.0, scale))
    }

    fn follow(&self, now: Instant) {
        self.now.set(Some(now));
        let Some((ui, (screen, ..))) = self.ui().zip(self.place()) else {
            return;
        };
        if ui.screen() != screen {
            ui.init(screen);
        }
        ui.frame(now);
    }

    /// Where a point of the UI around is in the one inside.
    fn inside(&self, event: &UIEvent) -> Option<Vec2> {
        let (_, at, scale) = self.place()?;
        let own = self.own.get()?;
        Some((own.to_local(event.position) - at) / scale)
    }

    fn on_pointer(&self, event: &mut UIEvent) {
        let (Some(ui), Some(at)) = (self.ui(), self.inside(event)) else {
            return;
        };
        ui.set_modifiers(event.modifiers);
        match event.kind {
            EventKind::MouseDown => {
                self.release(at);
                self.pressed.set(Some(event.button));
                ui.mouse_pressed(at, event.button);
                let drag = Drag::new(Held, Default::default());
                event.current.start_drag(drag);
                event.current.focus();
            }
            EventKind::MouseUp | EventKind::DragEnd => self.release(at),
            EventKind::MouseWheel => {
                ui.mouse_scrolled(at, event.delta);
            }
            EventKind::MouseLeave if self.pressed.get().is_none() => {
                ui.mouse_moved(OUTSIDE);
            }
            _ => {
                ui.mouse_moved(at);
            }
        }
        event.stop_propagation();
    }

    /// `mouseReleased`, once for every press.
    fn release(&self, at: Vec2) {
        if let Some((button, ui)) = self.pressed.take().zip(self.ui()) {
            let now = self.now.get().unwrap_or_else(Instant::now);
            ui.mouse_released(at, button, now);
        }
    }

    fn on_key(&self, event: &mut UIEvent) {
        let Some(ui) = self.ui() else {
            return;
        };
        let (key, scan_code) = (event.key_code, event.scan_code);
        match event.kind {
            EventKind::KeyDown => {
                ui.key_pressed(key, scan_code, event.modifiers);
            }
            EventKind::KeyUp => {
                ui.key_released(key, scan_code, event.modifiers);
            }
            _ => {
                if let Some(character) = event.character {
                    ui.char_typed(character);
                }
            }
        }
        event.stop_propagation();
    }

    /// `drawBackgroundAdditional`.
    pub(crate) fn paint(&self, to: &mut Painting<'_, '_>) {
        let Some((ui, (screen, at, scale))) = self.ui().zip(self.place()) else {
            return;
        };
        let pose =
            Mat4::from_translation(at.extend(0.0)) * Mat4::from_scale(Vec3::new(scale, scale, 1.0));
        to.context.pose_stack().push();
        to.context.pose_stack().mul(pose);
        if self.is_hud.get() {
            self.game.draw(to.context, Vec2::ZERO, vec(screen));
        }
        to.painter.draw_ui(to.context, &ui);
        to.context.pose_stack().pop();
    }
}

impl Widget for UiCanvas {
    fn element_name(&self) -> &str {
        "ui-canvas"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.style().set_background(texture(BORDER));
        element.style().set_overflow_visible(false);
        element.set_focusable(true);
        for kind in [
            EventKind::MouseDown,
            EventKind::MouseUp,
            EventKind::MouseMove,
            EventKind::MouseLeave,
            EventKind::MouseWheel,
            EventKind::DragSourceUpdate,
            EventKind::DragEnd,
        ] {
            element.on(kind, method(element, Self::on_pointer));
        }
        for kind in [EventKind::KeyDown, EventKind::KeyUp, EventKind::CharTyped] {
            element.on(kind, method(element, Self::on_key));
        }
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| {
                if let Some(ui) = own.ui() {
                    ui.tick();
                }
            }),
        );
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| own.stop()),
        );
        in_every_frame(element, Self::follow);
        // In a frame that gives it another size, that comes after the above.
        element.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| {
                if let Some(now) = own.now.get() {
                    own.follow(now);
                }
            }),
        );
    }
}

/// `ModularUIPreview` — a UI to look at, in a [`GraphView`]. A widget, as large as the UI's screen.
pub struct UiPreview {
    game: Rc<GameFrame>,
    own: Own,
    is_hud: Cell<bool>,
    ui: RefCell<Option<ModularUI>>,
    size: Cell<Size>,
    /// Whose margins and paddings are shown.
    pointed_out: RefCell<Option<UIElement>>,
}

impl UiPreview {
    /// `new ModularUIPreview(…)`, with nothing in it.
    pub fn new(tools: &EditorTools) -> Self {
        Self {
            game: Rc::clone(&tools.game),
            own: Own::default(),
            is_hud: Cell::new(false),
            ui: RefCell::default(),
            size: Cell::default(),
            pointed_out: RefCell::default(),
        }
    }

    /// `getPreviewModularUI`.
    pub fn ui(&self) -> Option<ModularUI> {
        self.ui.borrow().clone()
    }

    /// `loadUI` — shows this one, in place of the one before.
    pub fn load(&self, ui: UI, now: Instant) {
        self.clear();
        let ui = ModularUI::new(ui, now);
        if self.size.get() != Size::ZERO {
            ui.init(self.size.get());
        }
        self.ui.replace(Some(ui));
    }

    /// `clear`.
    pub fn clear(&self) {
        self.pointed_out.take();
        if let Some(ui) = self.ui.take() {
            ui.close();
        }
    }

    /// `setHud`.
    pub fn set_hud(&self, is_hud: bool) {
        self.is_hud.set(is_hud);
    }

    /// `initPreviewSize` — the size of the screen it is on. Nothing changes for one without any.
    pub fn resize(&self, size: Size) {
        if size.width <= 0 || size.height <= 0 || self.size.replace(size) == size {
            return;
        }
        if let Some(own) = self.own.get() {
            let room = vec(size);
            own.layout().width(room.x).height(room.y);
        }
        if let Some(ui) = self.ui() {
            ui.init(size);
        }
    }

    /// `renderUISpacing` — shows the margins and paddings of an element in it, or of none.
    pub fn point_out(&self, element: Option<UIElement>) {
        self.pointed_out.replace(element);
    }

    /// `getLastHoveredElement` — what is at a point of the UI around.
    pub fn at(&self, point: Vec2) -> Option<UIElement> {
        let own = self.own.get()?;
        self.ui()?.hit_test(own.to_local(point) - own.position())
    }

    /// `updateSelectionBox` — around an element in it with its margins, from the corner of the screen. What it is
    /// turned and scaled by counts.
    pub fn area_of(&self, element: &UIElement) -> Option<Area> {
        element.ui().filter(|ui| self.ui().as_ref() == Some(ui))?;
        let margin = element.computed_layout().margin;
        let from = element.position() - Vec2::new(margin.left, margin.top);
        let to = element.position() + element.size() + Vec2::new(margin.right, margin.bottom);
        let pose = element.local_to_world();
        let corners = [from, Vec2::new(to.x, from.y), to, Vec2::new(from.x, to.y)];
        let corners = corners.map(|corner| pose.project_point3(corner.extend(0.0)).truncate());
        Area::around(corners)
    }

    /// `fitPreview` — has the view show all of the UI, with a little around it.
    pub fn fit(&self, view: &GraphView) {
        const PADDING: f32 = 5.0;
        const LEAST_SCALE: f32 = 0.1;
        let (Some(own), Some(ui)) = (self.own.get(), self.ui()) else {
            return;
        };
        let at = own.location() + ui.root().position();
        view.fit(at - PADDING, at + ui.root().size() + PADDING, LEAST_SCALE);
    }

    /// `drawBackgroundAdditional`.
    pub(crate) fn paint(&self, to: &mut Painting<'_, '_>) {
        let Some(ui) = self.ui() else {
            return;
        };
        to.context.pose_stack().push();
        let at = Mat4::from_translation(to.frame.position.extend(0.0));
        to.context.pose_stack().mul(at);
        if self.is_hud.get() {
            self.game.draw(to.context, Vec2::ZERO, vec(ui.screen()));
        }
        to.painter.draw_ui(to.context, &ui);
        if let Some(element) = &*self.pointed_out.borrow() {
            Overlay::spacing(element).paint(to.context);
        }
        to.context.pose_stack().pop();
    }
}

impl Widget for UiPreview {
    fn element_name(&self) -> &str {
        "ui-preview"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| own.clear()),
        );
        in_every_frame(element, |own: &Self, now| {
            if let Some(ui) = own.ui().filter(|ui| ui.screen() != Size::ZERO) {
                ui.frame(now);
            }
        });
    }

    /// `isInsideTheScissorView`.
    fn overrides(&self) -> Overrides {
        Overrides {
            draws_outside_box: true,
            ..Overrides::default()
        }
    }
}

/// `SelectionBox` — a border, with the name of what is in it.
pub struct SelectionBox {
    /// The border.
    pub element: UIElement,
    /// `label`.
    pub label: UIElement,
}

impl SelectionBox {
    /// `new SelectionBox()`, which is not shown yet.
    pub fn new(kit: &Toolkit) -> Self {
        let element = kit.element(Plain);
        element.layout().position_type(Position::Absolute);
        element
            .style()
            .set_background(texture(&format!("border(1, {BLUE})")));
        element.set_allow_hit_test(false);
        let title = kit.element(Plain);
        let layout = title.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.position_type(Position::Absolute);
        layout.top(-15.0).height(14.0).padding_all(2.0);
        title.style().set_background(texture(BLUE));
        let label = kit.element(TextElement::label(kit));
        label.style().set(P::ADAPTIVE_WIDTH, true);
        title.add_child(&label);
        element.add_child(&title);
        set_displayed(&element, false);
        Self { element, label }
    }

    /// `updateSelectionBox` — puts it around an element that `preview` shows in `view`, or takes it away.
    pub fn follow(&self, selected: Option<&UIElement>, preview: &UiPreview, view: &GraphView) {
        let area = selected.and_then(|element| Some((element, preview.area_of(element)?)));
        set_displayed(&self.element, area.is_some());
        let Some((selected, area)) = area else {
            return;
        };
        let at = (area.min - view.offset()) * view.scale();
        let size = area.size() * view.scale();
        let layout = self.element.layout();
        layout.left(at.x).top(at.y).width(size.x).height(size.y);
        if let Some(label) = self.label.widget::<TextElement>() {
            label.set_text(Text::literal(name_of(selected)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::tools;
    use super::*;
    use crate::client::Client;
    use crate::gui::ui::elements::Bindable;
    use crate::gui::ui::elements::fixture::{NONE, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::rendering::fixture::{boxes, outline};
    use crate::gui::ui::rendering::{FrameInput, Surface};
    use crate::math::Size;

    const XML: &str = r##"<ui><root style="width: 100%; height: 100%">
        <text-field id="name" style="width: 20; height: 10; background: #ff0000ff"/>
    </root></ui>"##;

    /// `element` at 10, 10 in a UI of 100 by 100.
    fn show(client: &mut Client, element: &UIElement) -> ModularUI {
        let root = client.kit.element(Plain);
        root.layout().width(100.0).height(100.0).padding_all(10.0);
        root.add_child(element);
        let ui = client.open_screen(UI::new(root, Vec::new()), Instant::now());
        ui.init(Size::of(100, 100));
        ui.frame(Instant::now());
        ui
    }

    fn draw(client: &Client) -> crate::client::ClientFrame {
        let surface = Surface::new("window", Size::of(100, 100), 1.0);
        client
            .draw_screen(surface, FrameInput::default(), Instant::now(), true)
            .1
    }

    #[test]
    fn what_happens_in_a_canvas_happens_in_its_ui() {
        let (mut client, tools) = tools();
        let element = tools.kit.element(UiCanvas::new(&tools));
        element.layout().width(80.0).height(60.0);
        let ui = show(&mut client, &element);
        let canvas = of::<UiCanvas>(&element);
        let inner = tools.load_xml(XML).unwrap();
        canvas.start(inner, false, Instant::now());
        ui.frame(Instant::now());
        let own = canvas.ui().unwrap();
        assert_eq!(own.screen(), Size::of(80, 60));
        assert!(element.is_focused());

        // At 5, 5 of its own space.
        let at = Vec2::splat(15.0);
        ui.mouse_moved(at);
        assert_eq!(own.pointer(), Vec2::splat(5.0));
        ui.mouse_pressed(at, 0);
        let field = own.find("name").unwrap();
        assert!(field.is_focused() && element.is_focused());
        ui.mouse_moved(Vec2::new(200.0, 15.0));
        assert_eq!(
            own.pointer(),
            Vec2::new(190.0, 5.0),
            "a drag goes on outside"
        );
        assert!(own.is_dragging());
        ui.mouse_released(Vec2::new(200.0, 15.0), 0, Instant::now());
        assert!(!own.is_dragging());
        for character in "ok".chars() {
            ui.char_typed(character);
        }
        ui.key_pressed(259, 0, NONE);
        assert_eq!(of::<TextField>(&field).value(), "o");
        ui.tick();
        assert_eq!(own.ticks(), 1);

        let list = draw(&client).list;
        let first = list.batches().find(|batch| batch.material.name() == "fill");
        assert_eq!(boxes(&list, first.unwrap())[0], [10.0, 10.0, 20.0, 10.0]);
        element.remove_self();
        assert!(canvas.ui().is_none() && own.root().ui().is_none());
    }

    #[test]
    fn a_hud_is_as_large_as_the_screen_and_made_to_fit() {
        let (mut client, tools) = tools();
        tools.game.set_screen(Size::of(320, 160));
        let element = tools.kit.element(UiCanvas::new(&tools));
        element.layout().width(80.0).height(80.0);
        element.style().set_background(Default::default());
        let ui = show(&mut client, &element);
        let canvas = of::<UiCanvas>(&element);
        canvas.start(tools.load_xml(XML).unwrap(), true, Instant::now());
        ui.frame(Instant::now());
        let own = canvas.ui().unwrap();
        assert_eq!(own.screen(), Size::of(320, 160));
        // A quarter, in the middle: 20 from the top of 80.
        ui.mouse_moved(Vec2::new(12.0, 31.0));
        assert_eq!(own.pointer(), Vec2::new(8.0, 4.0));

        // The first frame asks for the picture of the game, and the next has it.
        draw(&client);
        assert!(client.game.is_wanted());
        let list = draw(&client).list;
        assert_eq!(outline(&list)[0], "image ldlib2:game_frame");
        let image = list.batches().next().unwrap();
        assert_eq!(boxes(&list, image), [[10.0, 30.0, 80.0, 40.0]]);
    }

    #[test]
    fn a_preview_shows_a_ui_and_what_is_selected_in_it() {
        let (mut client, tools) = tools();
        let graph = tools.kit.element(GraphView::new(&tools.kit));
        graph.layout().width(80.0).height(80.0);
        let view = of::<GraphView>(&graph);
        let element = tools.kit.element(UiPreview::new(&tools));
        view.content.add_child(&element);
        let frame = SelectionBox::new(&tools.kit);
        graph.add_child(&frame.element);
        let ui = show(&mut client, &graph);
        let preview = of::<UiPreview>(&element);
        let xml = r#"<ui><root style="width: 40; height: 20">
            <element id="a" style="width: 10; height: 5; margin-left: 2"/>
        </root></ui>"#;
        preview.load(tools.load_xml(xml).unwrap(), Instant::now());
        preview.resize(Size::of(60, 60));
        preview.resize(Size::of(0, 60));
        ui.settle();
        let own = preview.ui().unwrap();
        assert_eq!(
            (own.screen(), own.root().position()),
            (Size::of(60, 60), Vec2::new(10.0, 20.0))
        );
        let inner = own.find("a").unwrap();
        let area = preview.area_of(&inner).unwrap();
        assert_eq!(
            (area.min, area.max),
            (Vec2::new(10.0, 20.0), Vec2::new(22.0, 25.0))
        );
        assert_eq!(preview.area_of(&graph), None, "it is not in there");

        view.set_scale(2.0);
        view.set_offset(Vec2::new(5.0, 5.0));
        frame.follow(Some(&inner), preview, view);
        ui.settle();
        assert_eq!(frame.element.location(), Vec2::new(10.0, 30.0));
        assert_eq!(frame.element.size(), Vec2::new(24.0, 10.0));
        let label = of::<TextElement>(&frame.label).value();
        assert_eq!(label, Text::literal("element#a"));
        // Ten units in the view are five in the UI.
        let at = graph.content_position() + Vec2::new(16.0, 32.0);
        assert_eq!(preview.at(at), Some(inner));
        frame.follow(None, preview, view);
        ui.settle();
        assert!(!frame.element.is_displayed());

        preview.fit(view);
        assert!((view.scale() - 80.0 / 50.0).abs() < 1e-3);
        preview.clear();
        assert!(preview.ui().is_none() && preview.at(at).is_none());
    }
}
