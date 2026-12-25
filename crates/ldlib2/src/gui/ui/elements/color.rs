//! `ColorSelector` — a colour to pick from a square and two bars, or to type.
//!
//! The arithmetic of colours is [`ColorUtils`]. What is new here is the state in between. A colour is
//! picked by its hue, its saturation and its brightness, and those are more than the colour says: every
//! hue of black is black. So they are kept beside it, and a drag through black comes out as it went in.
//!
//! What a [`Texture`] can fill a box with is one colour. The square and the bars change along both sides,
//! by hue, which is not a blend of the colours at their ends either: that takes a shader, and
//! [`ColorSelector::gradient`] says what to give it.
//!
//! # Deviations
//!
//! - A colour that is set is kept to the letter. Java turns it into the three and back, and may be off by
//!   one.
//! - The bar for the hue goes by where the pointer is in its element, as the other two do. In Java it is
//!   wrong once anything around it is scaled.

use std::cell::Cell;

use glam::{Vec2, Vec3};
use taffy::{AlignItems, FlexDirection};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::widget::{Drag, EventKind, UIElement, UIEvent, Widget};
use super::controls::Button;
use super::skin::{self, texture};
use super::text::Text;
use super::text_field::{FieldMode, TextField};
use super::{Bindable, Bound, Own, Plain, Toolkit, method};
use crate::configurator::core::NumberType;
use crate::utils::color::ColorUtils;

const FULL: Length = Length::Percent(100.0);
/// The hue, saturation and brightness of a new one.
const INITIAL: Vec3 = Vec3::new(204.0 / 360.0, 0.72, 0.94);

/// `HSB_MODE` — which of the three the bar at the side is for. The square is for the other two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HsbMode {
    /// `H`.
    #[default]
    Hue,
    /// `S`.
    Saturation,
    /// `B`.
    Brightness,
}

impl HsbMode {
    /// Which of the three it is, and then the ones along the width and the height of the square.
    fn axes(self) -> (usize, usize, usize) {
        match self {
            Self::Hue => (0, 1, 2),
            Self::Saturation => (1, 0, 2),
            Self::Brightness => (2, 0, 1),
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Hue => Self::Saturation,
            Self::Saturation => Self::Brightness,
            Self::Brightness => Self::Hue,
        }
    }

    fn letter(self) -> &'static str {
        match self {
            Self::Hue => "H",
            Self::Saturation => "S",
            Self::Brightness => "B",
        }
    }
}

/// One of the three things to drag in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPart {
    /// `drawHsbContext` — the square.
    Square,
    /// `drawColorSlider` — the bar beside it, whose top is the most.
    Bar,
    /// `drawAlphaSlider` — the bar below, whose right is opaque.
    Alpha,
}

/// What to fill one of them with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    /// Hue, saturation, brightness and alpha of the corners, from 0 to 1: up left, up right, down left and
    /// down right. Between them it is these four numbers that are blended, and not the colours.
    pub corners: [[f32; 4]; 4],
    /// Where the mark goes that says what is picked, from 0 to 1 along both sides.
    pub mark: Vec2,
}

/// `ColorSelector`. Its value is a colour as ARGB.
pub struct ColorSelector {
    kit: Toolkit,
    own: Own,
    /// `pickerContainer`.
    pub picker: UIElement,
    /// `__color-selector_color-preview_display__` — the square.
    pub square: UIElement,
    /// `__color-selector_color-slider_bar__`.
    pub bar: UIElement,
    /// `__color-selector_alpha-slider_bar__`.
    pub alpha_bar: UIElement,
    /// `hsbButton`, a [`Button`] for the next [`HsbMode`].
    pub mode_button: UIElement,
    /// `textContainer`.
    pub texts: UIElement,
    /// The colour that is picked.
    pub preview: UIElement,
    /// `hexConfigurator`, a [`TextField`].
    pub hex: UIElement,
    /// The numbers of red, green and blue, each a [`TextField`].
    pub channels: [UIElement; 3],
    color: Bound<i32>,
    /// `h`, `s` and `b`, each from 0 to 1.
    hsb: Cell<Vec3>,
    alpha: Cell<f32>,
    mode: Cell<HsbMode>,
}

/// What is dragged while the pointer is down in one of the three.
struct ColorDrag;

/// `String.format("#%08x", argb)`.
fn hex(color: i32) -> String {
    format!("#{color:08x}")
}

fn read_hex(text: &str) -> Option<i32> {
    let digits = text.strip_prefix('#')?;
    // `from_str_radix` would take a sign.
    let is_hex = digits.len() == 8 && digits.bytes().all(|c| c.is_ascii_hexdigit());
    let color = u32::from_str_radix(digits, 16).ok().filter(|_| is_hex)?;
    Some(color as i32)
}

impl ColorSelector {
    /// `new ColorSelector()`.
    pub fn new(kit: &Toolkit) -> Self {
        let part = |name: &str| kit.part(&format!("__color-selector_{name}__"));
        let field = |name: &str| {
            let field = kit.element(TextField::new(kit));
            field.add_class(&format!("__color-selector_{name}-configurator__"));
            field.layout().height(10.0).flex(Some(1.0)).padding_all(1.0);
            field
        };
        let mode_button = kit.element(Button::new(kit));
        mode_button.add_class("__color-selector_hsb-button__");
        mode_button.layout().width(12.0).height(12.0);
        let preview = kit.element(Plain);
        preview.layout().width(10.0).height(10.0);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            picker: part("picker-container"),
            square: part("color-preview_display"),
            bar: part("color-slider_bar"),
            alpha_bar: part("alpha-slider_bar"),
            mode_button,
            texts: part("text-container"),
            preview,
            hex: field("hex"),
            channels: ["red", "green", "blue"].map(field),
            color: Bound::default(),
            hsb: Cell::new(INITIAL),
            alpha: Cell::new(1.0),
            mode: Cell::default(),
        }
    }

    /// Hue, saturation and brightness, each from 0 to 1.
    pub fn hsb(&self) -> Vec3 {
        self.hsb.get()
    }

    /// What the bar at the side is for.
    pub fn mode(&self) -> HsbMode {
        self.mode.get()
    }

    /// `onSwitchHSB`, to one in particular.
    pub fn set_mode(&self, mode: HsbMode) -> &Self {
        self.mode.set(mode);
        if let Some(button) = self.mode_button.widget::<Button>() {
            button.set_text(Text::literal(mode.letter()));
        }
        self
    }

    /// `refreshRGB` — the colour the three and the alpha stand for.
    fn compose(&self) -> i32 {
        let (hsb, alpha) = (self.hsb.get(), self.alpha.get());
        ColorUtils::hsb_to_rgb(hsb.x, hsb.y, hsb.z, alpha)
    }

    /// Writes the colour into everything that says it. What the user is typing is left as it is, if it
    /// says the same.
    fn refresh(&self) {
        let color = self.value();
        self.preview.style().set_background(Texture::fill(color));
        if let Some(field) = self.hex.widget::<TextField>()
            && read_hex(&field.raw_text()) != Some(color)
        {
            field.set_value(hex(color), false);
        }
        for (channel, number) in self.channels.iter().zip(channels(color)) {
            if let Some(field) = channel.widget::<TextField>()
                && field.raw_text().parse() != Ok(number)
            {
                field.set_value(number.to_string(), false);
            }
        }
    }

    /// What to fill one of the three with, and where its mark goes.
    pub fn gradient(&self, part: ColorPart) -> Gradient {
        let hsb = self.hsb.get();
        let (side, across, down) = self.mode.get().axes();
        let corners = [(0.0, 1.0), (1.0, 1.0), (0.0, 0.0), (1.0, 0.0)];
        match part {
            ColorPart::Square => Gradient {
                corners: corners.map(|(right, up)| {
                    let mut corner = hsb;
                    corner[across] = right;
                    corner[down] = up;
                    [corner.x, corner.y, corner.z, 1.0]
                }),
                mark: Vec2::new(hsb[across], 1.0 - hsb[down]),
            },
            ColorPart::Bar => Gradient {
                corners: corners.map(|(_, up)| {
                    // For the hue at its brightest, whatever is picked.
                    let mut corner = if side == 0 { Vec3::ONE } else { hsb };
                    corner[side] = up;
                    [corner.x, corner.y, corner.z, 1.0]
                }),
                mark: Vec2::new(0.5, 1.0 - hsb[side]),
            },
            ColorPart::Alpha => Gradient {
                corners: corners.map(|(right, _)| [hsb.x, hsb.y, hsb.z, right]),
                mark: Vec2::new(self.alpha.get(), 0.5),
            },
        }
    }

    /// `onAdjustColorSlider`, `onAdjustAlphaSlider` and `onAdjustHsbContext` — picks what is at the
    /// pointer, or at the nearest edge.
    fn on_adjust(&self, part: ColorPart, event: &mut UIEvent) {
        let area = event.current.clone();
        let size = area.size();
        if !area.is_active_in_hierarchy() || !size.cmpgt(Vec2::ZERO).all() {
            return;
        }
        let at = (area.to_local(event.position) - area.position()) / size;
        let at = at.clamp(Vec2::ZERO, Vec2::ONE);
        let (side, across, down) = self.mode.get().axes();
        let mut hsb = self.hsb.get();
        match part {
            ColorPart::Square => {
                hsb[across] = at.x;
                hsb[down] = 1.0 - at.y;
            }
            ColorPart::Bar => hsb[side] = 1.0 - at.y,
            ColorPart::Alpha => self.alpha.set(at.x),
        }
        self.hsb.set(hsb);
        if event.kind == EventKind::MouseDown {
            area.start_drag(Drag::new(ColorDrag, Texture::default()));
        }
        if self.color.replace(self.compose()) {
            self.refresh();
            self.color.notify();
        }
    }

    /// A line of the numbers: what it is for, and the field.
    fn line(&self, name: &str, field: &UIElement) -> UIElement {
        let line = self.kit.element(Plain);
        let layout = line.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.align_items(Some(AlignItems::Center));
        let label = self.kit.text_row(name);
        label.layout().width(10.0);
        line.add_child(&label);
        line.add_child(field);
        line
    }
}

/// Red, green and blue.
fn channels(color: i32) -> [i32; 3] {
    [
        ColorUtils::red_i(color),
        ColorUtils::green_i(color),
        ColorUtils::blue_i(color),
    ]
}

impl Bindable for ColorSelector {
    type Value = i32;

    fn bound(&self) -> &Bound<i32> {
        &self.color
    }

    fn set_value(&self, color: i32, notify: bool) {
        if !self.color.replace(color) {
            return;
        }
        self.alpha.set(ColorUtils::alpha(color));
        self.hsb.set(ColorUtils::rgb_to_hsb(color).into());
        self.refresh();
        if notify {
            self.color.notify();
        }
    }
}

impl Widget for ColorSelector {
    fn element_name(&self) -> &str {
        "color-selector"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        self.color.replace(self.compose());
        let around = |name: &str, inner: &UIElement, padding: f32, look: &str| {
            let around = self.kit.part(&format!("__color-selector_{name}__"));
            around.layout().padding_all(padding);
            around.style().set_background(texture(look));
            inner.layout().flex(Some(1.0));
            around.add_child(inner);
            around
        };
        let row = || {
            let row = self.kit.element(Plain);
            row.layout().flex_direction(FlexDirection::Row);
            row
        };
        let square = around("color-preview", &self.square, 5.0, skin::BORDER1_THICK_RT1);
        square.layout().flex(Some(1.0));
        let bar = around("color-slider", &self.bar, 3.0, skin::BORDER1_RT1);
        bar.layout().width(12.0);
        let alpha = around("alpha-slider", &self.alpha_bar, 3.0, skin::BORDER1_RT1);
        alpha.layout().height(12.0).flex_grow(Some(1.0));
        let (upper, lower) = (row(), row());
        upper.layout().flex(Some(1.0));
        upper.add_child(&square);
        upper.add_child(&bar);
        lower.add_child(&alpha);
        lower.add_child(&self.mode_button);
        self.picker.layout().width(FULL).aspect_ratio(Some(1.0));
        self.picker.add_child(&upper);
        self.picker.add_child(&lower);
        element.add_child(&self.picker);
        for (area, part) in [
            (&self.square, ColorPart::Square),
            (&self.bar, ColorPart::Bar),
            (&self.alpha_bar, ColorPart::Alpha),
        ] {
            for kind in [EventKind::MouseDown, EventKind::DragSourceUpdate] {
                area.on(
                    kind,
                    method(element, move |own: &Self, event| own.on_adjust(part, event)),
                );
            }
        }
        if let Some(button) = self.mode_button.widget::<Button>() {
            button.text.style().set(P::FONT_SIZE, 6.0);
            button.on_click(method(element, |own: &Self, _| {
                own.set_mode(own.mode().next());
            }));
        }
        self.set_mode(HsbMode::Hue);

        self.texts.layout().margin_top(2.0).gap_all(1.0);
        let line = row();
        line.layout().gap_all(2.0);
        line.layout().align_items(Some(AlignItems::Center));
        let copy = self.kit.element(Button::new(&self.kit));
        copy.layout().height(10.0).padding_horizontal(2.0);
        if let Some(button) = copy.widget::<Button>() {
            button.text.style().set(P::FONT_SIZE, 6.0);
            button.set_text("Copy");
            button.on_click(method(element, |own: &Self, _| {
                own.kit.game.set_clipboard(&hex(own.value()));
            }));
        }
        for part in [&self.preview, &self.hex, &copy] {
            line.add_child(part);
        }
        self.texts.add_child(&line);
        if let Some(field) = self.hex.widget::<TextField>() {
            field.set_text_validator(|text| read_hex(text).is_some());
            let own = element.downgrade();
            field.on_change(move |text| {
                let own = own.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                if let (Some(own), Some(color)) = (own, read_hex(text)) {
                    own.set_value(color, true);
                }
            });
        }
        for (index, (name, channel)) in ["r", "g", "b"].iter().zip(&self.channels).enumerate() {
            self.texts.add_child(&self.line(name, channel));
            let Some(field) = channel.widget::<TextField>() else {
                continue;
            };
            field.set_mode(FieldMode::number(NumberType::Integer, 0.0, 255.0));
            let own = element.downgrade();
            field.on_change(move |text| {
                let own = own.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                if let (Some(own), Ok(number)) = (own, text.parse()) {
                    let mut parts = channels(own.value());
                    parts[index] = number;
                    let [red, green, blue] = parts;
                    let alpha = ColorUtils::alpha_i(own.value());
                    own.set_value(ColorUtils::color(alpha, red, green, blue), true);
                }
            });
        }
        element.add_child(&self.texts);
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::super::fixture::{Bench, click, drag, of};
    use super::*;
    use crate::gui::ui::widget::ModularUI;

    /// One that is 100 wide, on a screen with room for it.
    fn selector(bench: &Bench) -> (UIElement, ModularUI) {
        let element = bench.load(r#"<color-selector style="width: 100"/>"#);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&element);
        (element.clone(), bench.kit.run(&root, 200, 200, ""))
    }

    /// The point that far into an element.
    fn at(element: &UIElement, x: f32, y: f32) -> (f32, f32) {
        (element.position() + element.size() * Vec2::new(x, y)).into()
    }

    fn argb(color: u32) -> i32 {
        color as i32
    }

    fn text(field: &UIElement) -> String {
        of::<TextField>(field).raw_text()
    }

    #[test]
    fn dragging_a_bar_and_the_square_makes_a_colour() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        assert_eq!(own.picker.size(), Vec2::splat(100.0));
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        own.on_change(move |color| log.borrow_mut().push(*color));

        // As saturated and as bright as it gets, and then all the way down to red.
        let (x, y) = at(&own.square, 1.0, 0.0);
        click(&ui, x - 0.01, y);
        drag(&ui, at(&own.bar, 0.5, 0.5), (0.0, 500.0));
        assert_eq!(hex(own.value()), "#ffff0000", "past the end");
        drag(&ui, at(&own.bar, 0.5, 0.1), at(&own.bar, 0.5, 2.0 / 3.0));
        assert_eq!(own.value(), argb(0xff00_ff00));
        assert_eq!(heard.borrow().last(), Some(&argb(0xff00_ff00)));
        assert_eq!(text(&own.hex), "#ff00ff00");
        assert_eq!(own.channels.each_ref().map(text), ["0", "255", "0"]);
        let shown = own.preview.style().background();
        assert_eq!(shown, Texture::fill(argb(0xff00_ff00)));

        drag(
            &ui,
            at(&own.alpha_bar, 0.9, 0.5),
            at(&own.alpha_bar, 0.5, 9.0),
        );
        assert_eq!(hex(own.value()), "#7f00ff00");
        drag(&ui, at(&own.square, 0.5, 0.5), at(&own.square, 0.0, 0.5));
        assert_eq!(hex(own.value()), "#7f808080");
        let before = heard.borrow().len();
        element.set_active(false);
        drag(&ui, at(&own.square, 0.5, 0.5), at(&own.square, 1.0, 0.5));
        assert_eq!(heard.borrow().len(), before);
    }

    #[test]
    fn a_hue_outlives_black_and_grey() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        own.set_value(argb(0xff00_00ff), false);
        drag(&ui, at(&own.square, 0.9, 0.1), (0.0, 500.0));
        assert_eq!(own.value(), argb(0xff00_0000));
        let (x, y) = at(&own.square, 1.0, 0.0);
        drag(&ui, at(&own.square, 0.1, 0.9), (x + 50.0, y - 50.0));
        assert_eq!(own.value(), argb(0xff00_00ff));
    }

    #[test]
    fn the_bar_is_for_one_of_three() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        own.set_value(argb(0xffff_0000), false);
        let press = || {
            let (x, y) = at(&own.mode_button, 0.5, 0.5);
            click(&ui, x, y);
            own.mode()
        };
        assert_eq!(press(), HsbMode::Saturation);
        drag(&ui, at(&own.bar, 0.5, 0.1), at(&own.bar, 0.5, 1.0));
        assert_eq!(own.value(), argb(0xffff_ffff));
        assert_eq!(press(), HsbMode::Brightness);
        drag(&ui, at(&own.bar, 0.5, 0.1), at(&own.bar, 0.5, 1.0));
        assert_eq!(own.value(), argb(0xff00_0000));
        // Now the square is hue by saturation.
        drag(&ui, at(&own.square, 0.5, 0.5), at(&own.square, 0.0, 0.0));
        assert_eq!(own.hsb(), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(press(), HsbMode::Hue);
    }

    #[test]
    fn a_colour_is_typed_as_a_whole_or_in_parts() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        let type_in = |field: &UIElement, text: &str| {
            field.focus();
            of::<TextField>(field).select(0, 99).insert(text);
            hex(own.value())
        };
        assert_eq!(type_in(&own.hex, "#80FF0102"), "#80ff0102");
        assert_eq!(text(&own.hex), "#80FF0102", "as it was typed");
        assert_eq!(own.channels.each_ref().map(text), ["255", "1", "2"]);
        for wrong in ["#80FF01", "80FF0102", "#+0FF0102", "", "#gggggggg"] {
            assert_eq!(type_in(&own.hex, wrong), "#80ff0102", "{wrong}");
        }
        assert_eq!(type_in(&own.channels[1], "77"), "#80ff4d02");
        assert_eq!(text(&own.hex), "#80ff4d02");
        assert_eq!(type_in(&own.channels[2], "256"), "#80ff4d02");
        assert_eq!(type_in(&own.channels[2], ""), "#80ff4d02");

        let copy = element.select("button").pop().unwrap();
        let (x, y) = at(&copy, 0.5, 0.5);
        click(&ui, x, y);
        assert_eq!(*bench.game.clipboard.borrow(), "#80ff4d02");
    }

    #[test]
    fn every_colour_is_kept_as_it_was_set() {
        let bench = Bench::new();
        let (element, _ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        for color in [
            0,
            -1,
            argb(0x0102_0304),
            argb(0x7f7f_8081),
            argb(0xff12_3456),
        ] {
            own.set_value(color, true);
            assert_eq!((own.value(), text(&own.hex)), (color, hex(color)));
        }
    }

    #[test]
    fn what_to_draw_says_where_the_mark_is() {
        let bench = Bench::new();
        let (element, _ui) = selector(&bench);
        let own = of::<ColorSelector>(&element);
        own.set_value(argb(0x8000_ffff), false);
        let square = own.gradient(ColorPart::Square);
        assert_eq!(square.mark, Vec2::new(1.0, 0.0));
        let expected = [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]];
        assert_eq!(
            square.corners.map(|corner| [corner[1], corner[2]]),
            expected
        );
        assert!(square.corners.iter().all(|corner| corner[0] == 0.5));
        let bar = own.gradient(ColorPart::Bar);
        assert_eq!(
            (bar.mark.y, bar.corners[0], bar.corners[2]),
            (0.5, [1.0; 4], [0.0, 1.0, 1.0, 1.0])
        );
        let alpha = own.gradient(ColorPart::Alpha);
        assert!((alpha.mark.x - 0.5).abs() < 0.01);
        assert_eq!((alpha.corners[0][3], alpha.corners[1][3]), (0.0, 1.0));
        own.set_mode(HsbMode::Saturation);
        let bar = own.gradient(ColorPart::Bar);
        assert_eq!(
            (bar.corners[0], bar.corners[2]),
            ([0.5, 1.0, 1.0, 1.0], [0.5, 0.0, 1.0, 1.0])
        );
    }
}
