//! `ColorConfigurator`, `HDRColorConfigurator`, `IGuiTextureConfigurator`, `IRendererConfigurator`, and
//! the slot of a stack — what is shown as a picture, and edited somewhere else.
//!
//! The two colours open a [`ColorSelector`] below them. A texture and a renderer are picked from the
//! editor's resources, which is [`Game::pick_resource`]. Where there are none, the text is asked for:
//! that of a texture is what a stylesheet has, and that of a renderer is JSON.
//!
//! None of it needs a device. A texture is a [`Texture`], and drawing one is `gui.texture`'s. A renderer
//! is whatever the game saves of one, and all this does is what Java does with it: put a
//! [`RENDERER_BLOCK`] with it into a [`Scene`], for the host to draw as it draws any block.
//!
//! [`Game::pick_resource`]: crate::gui::ui::elements::Game::pick_resource

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, from_value, json};
use taffy::{AlignItems, FlexDirection, Position};

use super::super::core::{
    Binding, ConfigNumber, Configurator, ConfiguratorKind, Editor, NumberEditor, NumberType,
    Registry, ValueConfigurator,
};
use super::row::OPEN_CLASS;
use super::{ConfiguratorRow, Edit, RowHooks};
use crate::gui::ui::elements::color::ColorSelector;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::scene::{Scene, SceneOptions};
use crate::gui::ui::elements::selector::place_below;
use crate::gui::ui::elements::skin::{self, texture as look};
use crate::gui::ui::elements::stacks::{FluidSlot, ItemSlot, fluid_from_json};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Bindable, Toolkit, set_displayed};
use crate::gui::ui::style::values::{Length, Texture, TextureShape};
use crate::gui::ui::widget::{EventKind, Plain, UIElement};
use crate::math::HDRColor;
use crate::utils::ColorUtils;
use crate::utils::data::{BlockInfo, BlockPos, BlockState, CompoundTag, ItemStack};
use crate::utils::virtual_level::VirtualLevel;

const FULL: Length = Length::Percent(100.0);
const LINE_HEIGHT: f32 = 14.0;
/// How large the picture of a renderer may be.
const SCENE_SIZE: f32 = 100.0;

/// `HDRColorConfigurator.INTENSITY_LABEL`.
pub const INTENSITY_LABEL: &str = "ldlib.gui.editor.name.hdr_intensity";
/// `RendererBlock` — a block that looks like the renderer its block entity has, under
/// [`RENDERER_KEY`].
pub const RENDERER_BLOCK: &str = "ldlib2:renderer_block";
/// Where the entity of a [`RENDERER_BLOCK`] has it.
pub const RENDERER_KEY: &str = "renderer";

/// `configurator_preview_bg` — a box to be clicked on, with `inside` in it.
fn swatch(kit: &Toolkit, inside: &UIElement) -> UIElement {
    let swatch = kit.part("configurator_preview_bg");
    swatch.layout().height(LINE_HEIGHT).padding_all(3.0);
    swatch.style().set_background(look(skin::RECT_RD_SOLID));
    inside.layout().height(FULL);
    swatch.add_child(inside);
    swatch
}

/// `show`, `hide` and `onClick` — has `panel` open when `swatch` is clicked, below it or, `by_row`, below
/// all of its row, and as wide as that is seen. It closes when something else is clicked.
fn open_below(swatch: &UIElement, panel: UIElement, by_row: bool) {
    panel.add_class("panel_bg");
    let layout = panel.layout();
    layout.position_type(Position::Absolute).padding_all(4.0);
    layout.min_width(100.0).max_width(150.0);
    panel.style().set_z_index(1);
    panel.style().set_background(look(skin::RECT_SOLID));
    panel.stop_interaction_events();
    let owner = swatch.downgrade();
    panel.set_enforce_focus(move |event| {
        // A press on the swatch closes it by itself. Closing it now would have that open it again.
        let owner = owner.upgrade();
        if !owner.is_some_and(|owner| owner.is_self_or_child_hovered()) {
            event.current.remove_self();
        }
    });
    panel.on(EventKind::LayoutChanged, |event| {
        event.current.adapt_position_to_screen();
    });
    let owner = swatch.downgrade();
    panel.on(EventKind::Removed, move |_| {
        if let Some(owner) = owner.upgrade() {
            owner.remove_class(OPEN_CLASS);
        }
    });
    let opened = panel.clone();
    swatch.on(EventKind::Removed, move |_| {
        opened.remove_self();
    });
    swatch.on(EventKind::MouseDown, move |event| {
        let swatch = event.current.clone();
        if panel.remove_self() || event.button != 0 || !swatch.is_active_in_hierarchy() {
            return;
        }
        let Some(ui) = swatch.ui() else {
            return;
        };
        let is_row = |element: &UIElement| element.widget::<ConfiguratorRow>().is_some();
        let row = swatch.ancestors().find(is_row).filter(|_| by_row);
        place_below(row.as_ref().unwrap_or(&swatch), &panel);
        if ui.root().add_child(&panel) {
            swatch.add_class(OPEN_CLASS);
            panel.focus();
        }
    });
}

/// `ColorConfigurator`.
pub(super) fn color(kit: &Toolkit, now: &Value, edit: Edit) -> UIElement {
    let now = now.as_i64().unwrap_or(-1) as i32;
    let inside = kit.element(Plain);
    inside.style().set_background(Texture::fill(now));
    let swatch = swatch(kit, &inside);
    let selector = bound(
        kit,
        ColorSelector::new(kit),
        |selector| selector.set_value(now, false),
        move |color| {
            inside.style().set_background(Texture::fill(*color));
            edit(Value::from(*color));
        },
    );
    open_below(&swatch, selector, false);
    swatch
}

/// `HDRColorConfigurator` — a colour, and how much brighter than that it is.
///
/// Without `alpha` there is none to pick, and it is 1. That has to be so for an emission, where it means
/// nothing.
pub(super) fn hdr_color(kit: &Toolkit, now: &Value, alpha: bool, edit: Edit) -> UIElement {
    let current = Rc::new(Cell::new(
        from_value::<HDRColor>(now.clone()).unwrap_or_default(),
    ));
    let inside = kit.text_row("");
    let show = {
        let inside = inside.clone();
        move |color: HDRColor| {
            inside
                .style()
                .set_background(Texture::fill(color.to_argb()));
            if let Some(text) = inside.widget::<TextElement>() {
                text.set_text(Text::literal(format!("HDR: {:.1}", color.intensity)));
            }
        }
    };
    show(current.get());
    let swatch = swatch(kit, &inside);
    let set: Rc<dyn Fn(HDRColor)> = {
        let current = Rc::clone(&current);
        Rc::new(move |color| {
            current.set(color);
            show(color);
            edit(json!(color));
        })
    };

    // `withPickerColor`.
    let (picked, change) = (Rc::clone(&current), Rc::clone(&set));
    let selector = bound(
        kit,
        ColorSelector::new(kit),
        |selector| {
            selector.set_value(current.get().base_argb(), false);
            if let Some(slider) = selector.alpha_bar.parent().filter(|_| !alpha) {
                set_displayed(&slider, false);
            }
        },
        move |argb| {
            let opacity = if alpha { ColorUtils::alpha(*argb) } else { 1.0 };
            let intensity = picked.get().intensity;
            change(HDRColor {
                a: opacity,
                intensity,
                ..HDRColor::from_argb(*argb)
            });
        },
    );
    let range = ConfigNumber::range(0.0, f32::MAX.into());
    let read = Rc::clone(&current);
    let binding = Binding::new(
        move || json!(read.get().intensity),
        move |value| {
            let intensity = value.as_f64().unwrap_or(1.0) as f32;
            set(current.get().with_intensity(intensity));
        },
    );
    let intensity = ValueConfigurator {
        editor: Editor::Number(NumberEditor::new(NumberType::Float, Some(&range))),
        binding,
        default: json!(1.0),
        force_update: true,
        children: None,
    };
    let intensity = Configurator::new(INTENSITY_LABEL, ConfiguratorKind::Value(intensity));
    let intensity = kit.element(ConfiguratorRow::new(kit, intensity, RowHooks::default()));

    let panel = kit.element(Plain);
    panel.add_child(&selector);
    panel.add_child(&intensity);
    open_below(&swatch, panel, true);
    swatch
}

/// `showTextureDialog` and `showRendererDialog` — has the user pick another when `element` is clicked,
/// and shows that with `show`.
fn pick_on_click(
    kit: &Toolkit,
    element: &UIElement,
    editor: Editor,
    now: Value,
    show: impl Fn(&Value) + 'static,
    edit: Edit,
) {
    show(&now);
    let kit = kit.clone();
    let now = Rc::new(RefCell::new(now));
    let current = Rc::clone(&now);
    let set: Edit = Rc::new(move |next: Value| {
        let is_new = edit(next.clone());
        if is_new {
            show(&next);
            current.replace(next);
        }
        is_new
    });
    element.on(EventKind::MouseDown, move |event| {
        let active = event.current.is_active_in_hierarchy();
        let Some(ui) = event.current.ui().filter(|_| active && event.button == 0) else {
            return;
        };
        let now = now.borrow().clone();
        if kit.game.pick_resource(&editor, &now, Rc::clone(&set)) {
            return;
        }
        let (title, read) = match editor {
            Editor::Texture => ("texture", read_texture as fn(&str) -> Option<Value>),
            _ => ("renderer", read_json as fn(&str) -> Option<Value>),
        };
        let set = Rc::clone(&set);
        let text = match (&editor, &now) {
            (_, Value::Null) => String::new(),
            (Editor::Texture, Value::String(text)) => text.clone(),
            (_, now) => now.to_string(),
        };
        let dialog = Dialog::text(
            &kit,
            title,
            &text,
            move |text| read(text).is_some(),
            move |text| {
                if let Some(value) = read(text) {
                    set(value);
                }
            },
        );
        if let Some(dialog) = dialog.widget::<Dialog>() {
            dialog.show(ui.root());
        }
        event.stop_propagation();
    });
}

fn read_texture(text: &str) -> Option<Value> {
    Some(Texture::parse(text)?.to_string().into())
}

fn read_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// `IGuiTextureConfigurator`, over the text a stylesheet has for one.
pub(super) fn texture(kit: &Toolkit, now: Value, edit: Edit) -> UIElement {
    let line = kit.element(Plain);
    let layout = line.layout();
    layout.flex_direction(FlexDirection::Row).gap_all(2.0);
    let name = kit.text_row("");
    name.layout().height(FULL).flex(Some(1.0));
    let picture = kit.element(Plain);
    picture.layout().height(FULL).aspect_ratio(Some(1.0));
    line.add_child(&name);
    line.add_child(&picture);
    let swatch = swatch(kit, &line);
    let show = move |now: &Value| {
        let shown = Texture::parse(now.as_str().unwrap_or_default()).unwrap_or_default();
        let text = match &shown.shape {
            TextureShape::Empty => String::new(),
            // `getResourceName`.
            TextureShape::Resource { path, .. } => path.clone(),
            _ => shown.to_string(),
        };
        if let Some(name) = name.widget::<TextElement>() {
            name.set_text(Text::literal(text));
        }
        picture.style().set_background(shown);
    };
    pick_on_click(kit, &swatch, Editor::Texture, now, show, edit);
    swatch
}

/// A level with nothing in it but a [`RENDERER_BLOCK`] that has this one.
pub(crate) fn level_with(renderer: &Value) -> VirtualLevel {
    let mut tag = CompoundTag::new();
    tag.insert(RENDERER_KEY.to_owned(), renderer.clone());
    let block = BlockInfo {
        has_block_entity: true,
        tag: Some(tag),
        ..BlockInfo::of(BlockState::of(RENDERER_BLOCK))
    };
    let mut level = VirtualLevel::new();
    level.add_block(BlockPos::ZERO, &block);
    level
}

/// `IRendererConfigurator`, over whatever the game saves of one. Nothing, for `IRenderer.EMPTY`, has no
/// block.
pub(super) fn renderer(kit: &Toolkit, now: Value, edit: Edit) -> UIElement {
    let preview = kit.element(Scene::new(kit));
    preview.add_class("preview_bg");
    let layout = preview.layout();
    layout.aspect_ratio(Some(1.0)).width(FULL).padding_all(3.0);
    layout.max_width(SCENE_SIZE).max_height(SCENE_SIZE);
    layout.align_self(Some(AlignItems::Center));
    preview.style().set_background(look(skin::BORDER1_RT1));
    if let Some(scene) = preview.widget::<Scene>() {
        scene.set_options(SceneOptions {
            marks_faces: false,
            marks_selected: false,
            ..SceneOptions::default()
        });
    }
    let shown = preview.downgrade();
    let show = move |now: &Value| {
        let Some(preview) = shown.upgrade() else {
            return;
        };
        if let Some(scene) = preview.widget::<Scene>() {
            scene.set_level(&Rc::new(RefCell::new(level_with(now))));
            scene.show((!now.is_null()).then_some(BlockPos::ZERO), true);
        }
    };
    pick_on_click(kit, &preview, Editor::Renderer, now, show, edit);
    preview
}

/// The slot beside the label of an `ItemStackAccessor`, a `FluidStackAccessor` or a
/// `BlockStateAccessor`. The value is edited in the rows below it.
pub(super) fn slot(kit: &Toolkit, registry: Registry, now: &Value) -> UIElement {
    let slot = if registry == Registry::Fluid {
        let slot = kit.element(FluidSlot::new(kit));
        if let Some(slot) = slot.widget::<FluidSlot>() {
            slot.set_value(fluid_from_json(now), false);
        }
        slot
    } else {
        let stack = from_value::<ItemStack>(now.clone()).ok();
        // `Block.asItem`, for the blocks that have an item of the same id.
        let block = || from_value::<BlockState>(now.clone()).ok();
        let stack = stack.or_else(|| Some(BlockInfo::of(block()?).item_stack_form()));
        let slot = kit.element(ItemSlot::new(kit));
        if let Some(slot) = slot.widget::<ItemSlot>() {
            slot.set_value(stack, false);
        }
        slot
    };
    slot.layout().width(LINE_HEIGHT).height(LINE_HEIGHT);
    slot
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Field, click_on, parts, type_into};
    use super::*;
    use crate::gui::ui::elements::controls::Button;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::elements::{Game, ResourcePicked};
    use crate::gui::ui::widget::ModularUI;
    use crate::utils::virtual_level::BlockGetter;

    fn swatch_of(row: &UIElement) -> UIElement {
        row.select(".configurator_preview_bg").remove(0)
    }

    fn panels(ui: &ModularUI) -> usize {
        ui.select(".panel_bg").len()
    }

    #[test]
    fn a_colour_is_picked_in_a_panel_that_closes() {
        let bench = Bench::new();
        let field = Field::new(json!(-1));
        let (row, ui) = field.show(&bench, field.describe(Editor::Color));
        let swatch = swatch_of(&row);
        assert_eq!(panels(&ui), 0);
        click_on(&ui, &swatch);
        ui.settle();
        assert_eq!(panels(&ui), 1);
        let selector = parts::<ColorSelector>(ui.root()).remove(0);
        assert!(selector.position().y >= swatch.position().y);
        of::<ColorSelector>(&selector).set_value(0xff00_ff00_u32 as i32, true);
        assert_eq!(field.get(), json!(0xff00_ff00_u32 as i32));
        ui.settle();
        let inside = swatch.children()[0].style().background();
        assert_eq!(inside, Texture::fill(0xff00_ff00_u32 as i32));

        // The swatch closes what it opened, and so does a press anywhere else.
        click_on(&ui, &swatch);
        assert_eq!(panels(&ui), 0);
        click_on(&ui, &swatch);
        assert_eq!(panels(&ui), 1);
        crate::gui::ui::elements::fixture::click(&ui, 199.0, 199.0);
        assert_eq!(panels(&ui), 0);
        click_on(&ui, &swatch);
        row.remove_self();
        assert_eq!(panels(&ui), 0, "nor does it outlive the row");
        // And one that is off does not open.
        ui.root().add_child(&row);
        row.set_active(false);
        ui.settle();
        click_on(&ui, &swatch);
        assert_eq!((panels(&ui), field.heard()), (0, 1));
    }

    #[test]
    fn a_panel_stays_while_the_field_makes_something_else_of_a_colour() {
        let bench = Bench::new();
        let field = Field::new(json!(-1));
        let mut described = field.describe(Editor::Color);
        if let ConfiguratorKind::Value(value) = &mut described.kind {
            let (read, write) = (Rc::clone(&field.held), Rc::clone(&field.held));
            // It is always opaque.
            let opaque = 0xff00_0000_u32 as i32;
            value.binding = Binding::new(
                move || read.borrow().clone(),
                move |color| {
                    let color = color.as_i64().unwrap_or(0) as i32;
                    write.replace(json!(color | opaque));
                },
            );
        }
        let (row, ui) = field.show(&bench, described);
        click_on(&ui, &swatch_of(&row));
        let selector = parts::<ColorSelector>(ui.root()).remove(0);
        of::<ColorSelector>(&selector).set_value(0x80ff_0000_u32 as i32, true);
        ui.tick();
        assert_eq!(panels(&ui), 1, "the user is in it");
        crate::gui::ui::elements::fixture::click(&ui, 199.0, 399.0);
        ui.tick();
        ui.settle();
        assert_eq!(panels(&ui), 0);
        let inside = swatch_of(&row).children()[0].style().background();
        assert_eq!(inside, Texture::fill(0xffff_0000_u32 as i32));
    }

    #[test]
    fn an_hdr_colour_is_a_colour_and_an_intensity() {
        let bench = Bench::new();
        for has_alpha in [true, false] {
            let field = Field::new(json!(HDRColor::white()));
            let described = field.describe(Editor::HdrColor { alpha: has_alpha });
            let (row, ui) = field.show(&bench, described);
            click_on(&ui, &swatch_of(&row));
            let selector = parts::<ColorSelector>(ui.root()).remove(0);
            let own = of::<ColorSelector>(&selector);
            assert_eq!(own.alpha_bar.parent().unwrap().is_displayed(), has_alpha);
            let fields = parts::<ConfiguratorRow>(ui.root());
            let intensity = parts::<TextField>(fields.last().unwrap()).remove(0);
            type_into(&intensity, "4");
            own.set_value(0x80ff_0000_u32 as i32, true);
            let alpha = if has_alpha { 128.0 / 255.0 } else { 1.0 };
            let red = HDRColor::new(1.0, 0.0, 0.0, alpha, 4.0);
            assert_eq!(field.get(), json!(red));
            assert_eq!(field.heard(), 2);
            type_into(&intensity, "-1");
            assert_eq!(field.get(), json!(red), "it only adds light");
            let text = swatch_of(&row).children().remove(0);
            let text = of::<TextElement>(&text).value();
            assert_eq!(text.0[0].content, "HDR: 4.0");
        }
    }

    #[test]
    fn a_texture_is_written_when_there_is_nothing_to_pick_from() {
        let bench = Bench::new();
        let field = Field::new(json!("#ffff0000"));
        let (row, ui) = field.show(&bench, field.describe(Editor::Texture));
        let answer = |text: &str| {
            click_on(&ui, &swatch_of(&row));
            ui.settle();
            let dialog = parts::<Dialog>(ui.root()).remove(0);
            type_into(&parts::<TextField>(&dialog)[0], text);
            click_on(&ui, &parts::<Button>(&dialog)[0]);
            assert!(parts::<Dialog>(ui.root()).is_empty());
        };
        answer("built-in(ui-mc:RECT)");
        let written = Texture::parse("built-in(ui-mc:RECT)").unwrap();
        assert_eq!(field.get(), json!(written.to_string()));
        let name = parts::<TextElement>(&swatch_of(&row)).remove(0);
        let text = of::<TextElement>(&name).value();
        assert_eq!(text.0[0].content, "ui-mc:RECT");
        answer("sprite(");
        assert_eq!(field.heard(), 1, "that is no texture");
    }

    /// A game that has the user pick the same thing always.
    struct Resources(Value);

    impl Game for Resources {
        fn pick_resource(&self, _: &Editor, _: &Value, picked: ResourcePicked) -> bool {
            picked(self.0.clone());
            true
        }
    }

    #[test]
    fn a_renderer_is_a_block_in_a_scene() {
        let mut bench = Bench::new();
        let model = json!({ "type": "ldlib2:json_model", "path": "minecraft:block/stone" });
        let game = Resources(model.clone());
        bench.tools = Toolkit::new(bench.kit.elements.properties(), game);
        let field = Field::new(Value::Null);
        let (row, ui) = field.show(&bench, field.describe(Editor::Renderer));
        let preview = parts::<Scene>(&row).remove(0);
        let scene = of::<Scene>(&preview);
        assert!(scene.blocks().is_empty(), "nothing to show");
        click_on(&ui, &preview);
        assert_eq!(field.get(), model);
        let block = BlockState::of(RENDERER_BLOCK);
        assert_eq!(scene.blocks(), [(BlockPos::ZERO, block)]);
        let level = scene.level();
        let entity = level.borrow().block_entity(BlockPos::ZERO).unwrap();
        assert_eq!(entity[RENDERER_KEY], model);
        assert_eq!(field.heard(), 1);
    }
}
