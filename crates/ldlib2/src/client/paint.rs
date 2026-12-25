//! What is special to each element, drawn: the `drawBackgroundAdditional` of all of Java's element classes.
//!
//! [`GuiContext::draw_ui`] draws what every element has, and asks for the rest: a text, the picture of a button,
//! a stack in a slot. Each element says what that is, as [`TextElement::drawn`], [`Button::texture`],
//! [`ItemSlot::view`], and here it goes to the context. [`Painter`] is a table of these by the type of the
//! [`Widget`], and not a method of it, for the elements do not know the renderer.
//!
//! A mod adds its own elements with [`Painter::add`].
//!
//! # Deviations
//!
//! - What an element shows over itself while it has the focus is under what is in it, and in Java over that. It is
//!   drawn when all of its contents are.

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Vec2};

use super::scene::ScenePass;
use crate::editor::ui::scene::SceneEditor;
use crate::gui::editor::canvas::{UiCanvas, UiPreview};
use crate::gui::editor::hierarchy::ElementNode;
use crate::gui::texture::{StackTexture, Stacks};
use crate::gui::ui::elements::ReadStyle;
use crate::gui::ui::elements::container::Tab;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::graph_view::GraphView;
use crate::gui::ui::elements::scene::Scene;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::stacks::{FluidSlot, ItemSlot, SlotView, fluid_to_json};
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::elements::text_area::TextArea;
use crate::gui::ui::elements::text_field::{Area, TextField};
use crate::gui::ui::elements::tree_list::{TreeList, ValueNode};
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::rendering::batch::{Material, Mesh, Quad, VertexFormat};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::ITreeNode;
use crate::gui::ui::widget::{DrawFrame, ModularUI, UIElement, Widget};
use crate::math::Size;
use crate::nodegraph::gui::element::GraphCanvas;
use crate::utils::xml::TextLine;

/// What is selected in a text. In Java it is blue, and every pixel under it is turned around.
const SELECTION: i32 = 0x8000_00ff_u32 as i32;
/// `T_BRIGHT_RED` and `T_WHITE` — where something may not be dropped, and where it may.
const DROP: [i32; 2] = [0x88ff_0000_u32 as i32, 0x88ff_ffff_u32 as i32];
/// The part of a [`TextArea`] its text is in.
const TEXT_VIEW: &str = "__text-area_content-view__";

/// An element that is being drawn.
pub struct Painting<'p, 'a> {
    /// Where to. Its pose is that of the space the element is laid out in.
    pub context: &'p mut GuiContext<'a>,
    /// Which.
    pub element: &'p UIElement,
    /// Where it is.
    pub frame: &'p DrawFrame,
    /// For what is drawn in it in turn.
    pub painter: &'p Painter,
}

type Paint = Rc<dyn Fn(&mut Painting<'_, '_>)>;

/// How every kind of element is drawn. See [the module](self).
pub struct Painter {
    paints: HashMap<TypeId, Paint>,
    /// The scenes in the frame that is being built.
    scenes: RefCell<Vec<ScenePass>>,
    /// How many there were in this frame before those.
    seen_scenes: Cell<usize>,
}

impl Default for Painter {
    /// With all elements of this crate.
    fn default() -> Self {
        let mut painter = Self {
            paints: HashMap::new(),
            scenes: RefCell::default(),
            seen_scenes: Cell::new(0),
        };
        painter.add(|own: &Button, to| to.fill(&own.texture()));
        painter.add(|own: &Tab, to| to.fill(&own.texture()));
        painter.add(|own: &Selector, to| to.fill(&own.overlay()));
        painter.add(text);
        painter.add(text_field);
        painter.add(|own: &ItemSlot, to| {
            to.slot(own.view(), |stack| Stacks::Items(vec![stack]));
        });
        painter.add(|own: &FluidSlot, to| {
            to.slot(own.view(), |stack| {
                Stacks::Fluids(vec![fluid_to_json(Some(&stack))])
            });
        });
        painter.add(|own: &GraphView, to| {
            for (area, color) in own.grid() {
                to.box_of(area, color);
            }
        });
        painter.add(|own: &GraphCanvas, to| own.draw(to.context, &mut |_, _| {}));
        painter.add(scene);
        painter.add(|own: &UiCanvas, to| own.paint(to));
        painter.add(|own: &UiPreview, to| own.paint(to));
        painter.add_tree::<ValueNode>();
        painter.add_tree::<ElementNode>();
        painter
    }
}

impl Painter {
    /// Has the elements of a widget drawn like this, in place of how they were.
    pub fn add<W: Widget>(&mut self, paint: impl Fn(&W, &mut Painting<'_, '_>) + 'static) {
        let paint = move |to: &mut Painting<'_, '_>| {
            let element = to.element;
            if let Some(own) = element.widget::<W>() {
                paint(own, to);
            }
        };
        self.paints.insert(TypeId::of::<W>(), Rc::new(paint));
    }

    /// The same for a [`TreeList`], of which there is one for each kind of node: it shows where a row would go.
    pub fn add_tree<N: ITreeNode + 'static>(&mut self) {
        self.add(|own: &TreeList<N>, to| {
            if let Some((area, is_allowed)) = own.drop_indicator() {
                to.box_of(area, DROP[usize::from(is_allowed)]);
            }
        });
    }

    /// Draws a whole UI where the pose has it, and what is dragged in it over all of that.
    pub fn draw_ui(&self, context: &mut GuiContext<'_>, ui: &ModularUI) {
        context.draw_ui(ui, &mut |context, element, frame| {
            self.paint(context, element, frame);
        });
        if let Some(drag) = ui.drag() {
            context.flush();
            context.draw_texture(&drag.texture, ui.pointer() + drag.offset, drag.size);
        }
    }

    /// What [`GuiContext::draw_ui`] calls for each element.
    pub fn paint(&self, context: &mut GuiContext<'_>, element: &UIElement, frame: &DrawFrame) {
        let mut to = Painting {
            context,
            element,
            frame,
            painter: self,
        };
        let widget: &dyn Any = element.as_widget();
        if let Some(paint) = self.paints.get(&widget.type_id()) {
            paint(&mut to);
        } else if element.has_class(TEXT_VIEW) {
            let mut around = element.ancestors();
            let area = around.find(|around| around.widget::<TextArea>().is_some());
            if let Some(area) = &area
                && let Some(own) = area.widget::<TextArea>()
            {
                text_area(area, own, &mut to);
            }
        }
    }

    /// The scenes that were drawn since the last time. Their images have to be there before the UI is.
    pub fn take_scenes(&self) -> Vec<ScenePass> {
        let scenes = self.scenes.take();
        self.seen_scenes.set(self.seen_scenes.get() + scenes.len());
        scenes
    }

    /// The frame is over, and its images can be drawn over in the next.
    pub fn end_frame(&self) {
        self.scenes.take();
        self.seen_scenes.set(0);
    }
}

impl Painting<'_, '_> {
    /// A texture on all of the element.
    pub fn fill(&mut self, texture: &Texture) {
        let (at, size) = (self.frame.position, self.frame.size);
        self.context.draw_texture(texture, at, size);
    }

    /// `drawSolidRect`.
    fn box_of(&mut self, (at, size): Area, color: i32) {
        self.context.draw_texture(&Texture::fill(color), at, size);
    }

    /// `LDLibFonts.drawText`, `size` high. A run that has a colour is in that, but no more opaque than the rest.
    pub fn line(&mut self, line: &TextLine, at: Vec2, size: f32, color: i32, has_shadow: bool) {
        let context = &mut *self.context;
        let scale = size / context.host.line_height();
        if !(scale.is_finite() && scale > 0.0) {
            return;
        }
        context.pose_stack().push();
        let place = Mat4::from_translation(at.extend(0.0));
        let zoom = Mat4::from_scale(Vec2::splat(scale).extend(1.0));
        context.pose_stack().mul(place * zoom);
        let mut x = 0.0;
        for (text, style) in line {
            let own = style
                .color
                .map_or(color, |own| color & !0xff_ffff | own & 0xff_ffff);
            context.draw_styled(text, style, Vec2::new(x, 0.0), own, has_shadow);
            x += context.host.styled_width(text, style);
        }
        context.pose_stack().pop();
    }

    fn slot<S>(&mut self, view: Option<SlotView<S>>, stacks: impl Fn(S) -> Stacks) {
        let Some(view) = view else {
            return;
        };
        let (at, size) = view.area;
        for texture in [view.backdrop, view.overlay].into_iter().flatten() {
            self.context.draw_texture(&texture, at, size);
        }
        if let Some((stack, (at, size))) = view.stack {
            let texture = StackTexture::new(stacks(stack));
            self.context.draw_texture(&texture, at, size);
        }
        if let Some(texture) = view.hover {
            self.context.draw_texture(&texture, at, size);
        }
    }

    /// What is selected and the caret, over the text.
    fn marks(
        &mut self,
        selection: impl IntoIterator<Item = Area>,
        caret: Option<Area>,
        caret_color: i32,
    ) {
        for area in selection {
            self.box_of(area, SELECTION);
        }
        if let Some(area) = caret {
            // Half a second on, and half a second off.
            let is_on = (self.context.input.time.as_millis() / 500).is_multiple_of(2);
            if is_on {
                self.box_of(area, caret_color);
            }
        }
    }
}

/// `TextElement.drawBackgroundAdditional`.
fn text(own: &TextElement, to: &mut Painting<'_, '_>) {
    let element = to.element;
    let (size, color) = (element.float(P::FONT_SIZE), element.int(P::TEXT_COLOR));
    let has_shadow = element.flag(P::TEXT_SHADOW);
    for line in own.drawn(to.context.input.time.as_millis() as u64) {
        to.line(&line.text, line.position, size, color, has_shadow);
    }
}

fn text_field(own: &TextField, to: &mut Painting<'_, '_>) {
    if let Some(view) = own.view() {
        let size = to.element.float(P::FONT_SIZE);
        to.line(&view.text, view.position, size, view.color, view.has_shadow);
        to.marks(view.selection, view.caret, to.element.int(P::CURSOR_COLOR));
    }
    to.fill(&own.overlay());
}

/// `drawContentView`, of the part with the text in it, which is in `area`.
fn text_area(area: &UIElement, own: &TextArea, to: &mut Painting<'_, '_>) {
    let size = area.float(P::FONT_SIZE);
    if let Some(view) = own.view() {
        for line in &view.lines {
            to.line(&line.text, line.position, size, view.color, view.has_shadow);
        }
        to.marks(view.selection, view.caret, area.int(P::CURSOR_COLOR));
    }
    to.fill(&own.overlay());
}

/// `FBOWorldSceneRenderer.render` — the scene is a pass for the host, and here the picture that comes of it.
fn scene(own: &Scene, to: &mut Painting<'_, '_>) {
    own.advance(to.context.input.partial_tick);
    let (at, size) = (to.element.content_position(), to.element.content_size());
    // As many pixels as it covers on the screen.
    let pose = to.context.pose();
    let along = |axis: Vec2| pose.transform_vector3(axis.extend(0.0)).length();
    let scale = Vec2::new(along(Vec2::X), along(Vec2::Y)) * to.context.surface().gui_scale;
    let pixels = (size * scale).ceil();
    if !pixels.is_finite() {
        return;
    }
    let pixels = Size::of(pixels.x as i32, pixels.y as i32);
    let index = to.painter.seen_scenes.get() + to.painter.scenes.borrow().len();
    let name = format!("ldlib2:scene/{index}");
    let Some(mut pass) = ScenePass::new(name.clone(), pixels, own) else {
        return;
    };
    let around = to.element.ancestors();
    for around in around {
        if let Some(editor) = around.widget::<SceneEditor>() {
            pass.items.extend(editor.items());
        }
    }
    to.painter.scenes.borrow_mut().push(pass);
    let mut mesh = Mesh::new(VertexFormat::Plain);
    mesh.quad(Quad::new(at, size), &[1.0; 4]);
    to.context.draw_mesh(Material::Image(name), mesh);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::gui::ui::elements::Bindable;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::rendering::FrameInput;
    use crate::gui::ui::rendering::batch::{DrawList, HostContent, Step};
    use crate::gui::ui::rendering::fixture::{TestHost, boxes, drawn, outline};
    use crate::gui::ui::widget::fixture::restyle;
    use crate::utils::data::{BlockPos, BlockState, ItemStack};

    fn draw(painter: &Painter, ui: &ModularUI, time: u64) -> DrawList {
        let input = FrameInput {
            time: Duration::from_millis(time),
            ..FrameInput::default()
        };
        painter.end_frame();
        drawn(&TestHost::default(), input, |context| {
            painter.draw_ui(context, ui);
        })
    }

    /// `text` and where it is, for each text there is.
    fn texts(list: &DrawList) -> Vec<(String, Vec2, i32)> {
        let texts = list.steps.iter().filter_map(|step| match step {
            Step::Host(draw) => match &draw.content {
                HostContent::Text { text, position, .. } => {
                    let at = draw.pose.transform_point3(position.extend(0.0));
                    Some((text.clone(), at.truncate(), draw.color))
                }
                _ => None,
            },
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn a_text_is_drawn_run_by_run() {
        let bench = Bench::new();
        let label = bench.load(
            r#"<label style="width: 90; height: 18; font-size: 18"><style bold="true">ab</style><style color="0xff0000">c</style></label>"#,
        );
        restyle(&label, "text-color: #80ffffff; text-shadow: false");
        let ui = bench.show(&label);
        let drawn = texts(&draw(&Painter::default(), &ui, 0));
        assert_eq!(drawn.len(), 2);
        let (first, second) = (&drawn[0], &drawn[1]);
        assert_eq!((&*first.0, &*second.0), ("ab", "c"));
        // Two bold characters of seven, twice as large.
        assert_eq!(second.1 - first.1, Vec2::new(28.0, 0.0));
        assert_eq!(first.2 as u32, 0x80ff_ffff);
        assert_eq!(second.2 as u32, 0x80ff_0000, "as opaque as the rest");
    }

    #[test]
    fn a_button_has_its_picture_and_its_text_over_it() {
        let bench = Bench::new();
        let button = bench.load(r##"<button text="Go" style="width: 40; height: 20"/>"##);
        let base = "base-background: #ff112233; background: empty";
        restyle(&button, base);
        let ui = bench.show(&button);
        let list = draw(&Painter::default(), &ui, 0);
        assert_eq!(outline(&list), ["fill", "text Go"]);
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[0.0, 0.0, 40.0, 20.0]]);
    }

    #[test]
    fn a_field_has_a_caret_that_blinks_and_an_area_its_lines() {
        let bench = Bench::new();
        let field = bench.load(r##"<text-field style="width: 60; height: 14; background: empty; focus-overlay: empty"/>"##);
        of::<TextField>(&field).set_value("abc".to_owned(), false);
        let ui = bench.show(&field);
        let painter = Painter::default();
        assert_eq!(outline(&draw(&painter, &ui, 0)), ["text abc"]);
        field.focus();
        assert_eq!(outline(&draw(&painter, &ui, 0)), ["text abc", "fill"]);
        assert_eq!(outline(&draw(&painter, &ui, 500)), ["text abc"]);

        let area = bench.load(r##"<text-area style="width: 90; height: 60"/>"##);
        let lines = ["one", "two"].map(str::to_owned).to_vec();
        of::<TextArea>(&area).set_value(lines, false);
        let ui = bench.show(&area);
        let drawn = texts(&draw(&painter, &ui, 0));
        let words: Vec<_> = drawn.iter().map(|(text, ..)| &**text).collect();
        assert_eq!(words, ["one", "two"]);
        assert!(drawn[1].1.y > drawn[0].1.y);
    }

    #[test]
    fn a_slot_shows_its_stack() {
        let bench = Bench::new();
        let slot = bench.load(r##"<item-slot style="background: empty; slot-overlay: empty"/>"##);
        let ui = bench.show(&slot);
        let painter = Painter::default();
        assert_eq!(outline(&draw(&painter, &ui, 0)), [""; 0]);
        let stack = ItemStack::of("minecraft:apple", 3);
        of::<ItemSlot>(&slot).set_value(Some(stack), false);
        assert_eq!(outline(&draw(&painter, &ui, 0)), ["item minecraft:apple"]);
    }

    #[test]
    fn a_scene_is_a_pass_and_a_picture_of_it() {
        let bench = Bench::new();
        let root = bench.kit.element("root", "");
        for _ in 0..2 {
            let element = bench.tools.element(Scene::new(&bench.tools));
            restyle(&element, "width: 40; height: 20; padding-all: 0");
            let own = of::<Scene>(&element);
            let level = own.level();
            let mut level = level.borrow_mut();
            level.set_block(BlockPos::ZERO, BlockState::of("minecraft:stone"));
            drop(level);
            own.show([BlockPos::ZERO], true);
            root.add_child(&element);
        }
        let ui = bench.show(&root);
        let painter = Painter::default();
        let list = draw(&painter, &ui, 0);
        let images = outline(&list);
        assert_eq!(images, ["image ldlib2:scene/0", "image ldlib2:scene/1"]);
        let passes = painter.take_scenes();
        assert_eq!(passes.len(), 2);
        assert_eq!(
            (passes[1].target.as_str(), passes[1].size),
            ("ldlib2:scene/1", Size::of(40, 20))
        );
        assert_eq!(passes[0].blocks.len(), 1);
        assert_eq!(painter.take_scenes(), []);
        // Another UI in the same frame has others.
        drawn(&TestHost::default(), FrameInput::default(), |context| {
            painter.draw_ui(context, &ui);
        });
        assert_eq!(painter.take_scenes()[0].target, "ldlib2:scene/2");
    }

    /// Draws a red box, half as large as it is.
    struct Half;

    impl Widget for Half {
        fn element_name(&self) -> &str {
            "half"
        }
    }

    #[test]
    fn a_mod_can_draw_its_own_and_what_is_dragged_is_over_all() {
        let bench = Bench::new();
        let element = bench.tools.element(Half);
        restyle(&element, "width: 20; height: 10");
        let ui = bench.show(&element);
        let mut painter = Painter::default();
        assert_eq!(draw(&painter, &ui, 0), DrawList::default());
        painter.add(|_: &Half, to: &mut Painting<'_, '_>| {
            let (at, size) = (to.frame.position, to.frame.size / 2.0);
            to.context.draw_texture(&Texture::fill(-1), at, size);
        });
        let list = draw(&painter, &ui, 0);
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[0.0, 0.0, 10.0, 5.0]]);

        ui.mouse_moved(Vec2::new(12.0, 6.0));
        let drag = crate::gui::ui::widget::Drag::new((), Texture::fill(-1));
        assert!(element.start_drag(drag.sized(Vec2::splat(4.0))));
        let list = draw(&painter, &ui, 0);
        let last = list.batches().last().unwrap();
        assert_eq!(boxes(&list, last), [[10.0, 4.0, 4.0, 4.0]]);
        ui.frame(Instant::now());
    }
}
