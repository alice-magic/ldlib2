//! `ItemSlot` and `FluidSlot` — a box with an item in it, and one with a fluid.
//!
//! # What of a slot is the game's
//!
//! Three things, and each goes where it differs:
//!
//! - **What an item is called** is the same for all of them, and so it is in [`Game`](super::Game):
//!   [`item_tooltips`](super::Game::item_tooltips), [`fluid`](super::Game::fluid) and
//!   [`first_item_of`](super::Game::first_item_of).
//! - **Which item it is** differs from slot to slot. In a menu it is what an [`ItemHandlerSlot`] has, by
//!   [`ItemSlot::bind`]. One that only shows something keeps it itself, or has it from a closure, with
//!   [`bind_source`]. Whoever wants to know that an item was put in listens with [`Bindable::on_change`].
//! - **What a click does** is the container's. An item slot leaves a press to the game's own screen, with
//!   [`UIEvent::leave_to_game`], and tells it where the slot is: [`ItemSlot::menu_position`]. A fluid slot
//!   calls [`FluidSlot::on_container`], and filling and emptying what the player holds happens there.
//!
//! What the two draw is one [`SlotView`].
//!
//! # What was dropped
//!
//! - JEI, REI and EMI. Such a plugin asks for [`ItemSlot::lookup`] and gives something with
//!   [`Bindable::set_value`]. Whether that is allowed is saved, as in Java.
//! - `isAllowClickFilled` and `isAllowClickDrained`: only the method that is [`FluidSlot::on_container`]
//!   now reads them, and whoever writes that knows what it allows.
//! - Which slots a stack is being spread over. The game's screen works that out, and says what a slot will
//!   have: [`ItemSlot::set_preview`].
//!
//! # Deviations
//!
//! - No item is `None`, and so is one of air or of a count of zero. Nothing else has to be asked.
//! - `allow-xei-lookup` in XML is read. Java looks whether it is there, and then reads `allow-xei-Lookup`.
//! - A tooltip does not raise the capacity of a tank that holds more. It says that it does.
//! - What a file has a slot show is not put into the inventory it is bound to. Java does that.
//!
//! [`bind_source`]: super::bind_source

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Map, Value, json};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::util::TextFormattingUtil;
use super::super::widget::{EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::keywords::{FillDirection, Horizontal, Vertical};
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::text_field::Area;
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, saved_flag};
use crate::configurator::core::{
    ConfigNumber, ConfiguratorGroup, Editor, NumberEditor, NumberType, Registry,
};
use crate::gui::slot::ItemHandlerSlot;
use crate::utils::data::{CompoundTag, ItemStack};
use crate::utils::ray::FluidHelper;
use crate::utils::xml::{Element, FluidStack};

const FULL: Length = Length::Percent(100.0);
/// From this many on, a count would not fit into its slot.
const LONG_COUNT: i32 = 1000;

/// `drawBackgroundAdditional` of both slots, but for the drawing: from back to front, each where the
/// element has its content.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotView<S> {
    /// Where all of it goes. An item is 16 units wide, and is made to fit.
    pub area: Area,
    /// `DRAGGING_BG`, behind an item that is about to be put there.
    pub backdrop: Option<Texture>,
    /// `slot-overlay`, for a slot that is empty or always has it.
    pub overlay: Option<Texture>,
    /// What is in it, and the part of the slot that it fills.
    pub stack: Option<(S, Area)>,
    /// `hover-overlay`, while the pointer is over it.
    pub hover: Option<Texture>,
}

/// What both slots draw around what is in them.
fn view<S>(own: &UIElement, stack: Option<S>, fill: impl FnOnce(&S) -> Area) -> SlotView<S> {
    let shows_overlay = stack.is_none() || !own.flag(P::SHOW_SLOT_OVERLAY_ONLY_EMPTY);
    let is_hovered = own.is_self_or_child_hovered();
    SlotView {
        area: (own.content_position(), own.content_size()),
        backdrop: None,
        overlay: shows_overlay.then(|| own.texture(P::SLOT_OVERLAY)),
        stack: stack.map(|stack| {
            let area = fill(&stack);
            (stack, area)
        }),
        hover: is_hovered.then(|| own.texture(P::HOVER_OVERLAY)),
    }
}

/// What both constructors do.
fn init_slot(element: &UIElement, background: &str) {
    element.layout().width(18.0).height(18.0).padding_all(1.0);
    element.style().set_background(texture(background));
    let hover = texture(skin::HALF_WHITE);
    element.style().set(P::HOVER_OVERLAY, hover);
}

/// What both have in a file besides what is in them.
fn save_lookup(allows: bool, saved: &mut CompoundTag) {
    if !allows {
        saved.insert("allowXEILookup".to_owned(), json!(false));
    }
}

fn load_lookup(saved: &CompoundTag) -> bool {
    !saved.contains_key("allowXEILookup") || saved_flag(saved, "allowXEILookup")
}

// ---- items ----

/// `ItemSlot`. Its value is the item in it.
pub struct ItemSlot {
    kit: Toolkit,
    own: Own,
    /// `slot`. `None` is a `LocalSlot`.
    slot: RefCell<Option<Rc<ItemHandlerSlot>>>,
    /// What is in it without one.
    stack: Bound<Option<ItemStack>>,
    preview: RefCell<Option<ItemStack>>,
    /// `editorItemDisplay` — what a file or an editor put in, to look at.
    shown: RefCell<Option<ItemStack>>,
    allows_lookup: Cell<bool>,
}

/// `ItemStack.isEmpty`.
pub(crate) fn some_item(stack: Option<ItemStack>) -> Option<ItemStack> {
    stack.filter(|stack| stack.count > 0 && stack.id != "minecraft:air")
}

impl ItemSlot {
    /// `new ItemSlot()`, with nothing in it.
    pub fn new(kit: &Toolkit) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            slot: RefCell::default(),
            stack: Bound::default(),
            preview: RefCell::default(),
            shown: RefCell::default(),
            allows_lookup: Cell::new(true),
        }
    }

    /// `bind` — its item is what is in `slot` from now on, and what is put in here is put in there. A
    /// [menu](crate::gui::holder::ModularUIContainerMenu) that has this in its UI has that slot.
    pub fn bind(&self, slot: impl Into<Rc<ItemHandlerSlot>>) -> &Self {
        self.slot.replace(Some(slot.into()));
        self.add_to_menu();
        self
    }

    /// `addSlotToTheMenu`.
    fn add_to_menu(&self) {
        if let (Some(slot), Some(own)) = (self.slot(), self.own.get())
            && let Some(ui) = own.ui()
        {
            ui.sync_manager().add_slot(slot, &own);
        }
    }

    /// `getSlot`, if it was bound to one.
    pub fn slot(&self) -> Option<Rc<ItemHandlerSlot>> {
        self.slot.borrow().clone()
    }

    /// `draggingItem` and `quickCraftSlots` — shows what the slot would have if what the user is dragging
    /// were let go now, or what is in it again.
    pub fn set_preview(&self, stack: Option<ItemStack>) -> &Self {
        self.preview.replace(some_item(stack));
        self
    }

    /// `updateSlotPosition` — where the game's own slot has to be for the user to hit it, seen from the
    /// corner of the UI. `None` outside of one.
    pub fn menu_position(&self) -> Option<Vec2> {
        let own = self.own.get()?;
        let root = own.ui()?.root().position();
        Some((own.content_position() - root).trunc())
    }

    /// `clickableIngredient` — the item a recipe viewer should look up while the pointer is here.
    pub fn lookup(&self) -> Option<ItemStack> {
        self.value().filter(|_| self.allows_lookup.get())
    }

    /// `setAllowXEILookup`.
    pub fn set_allow_lookup(&self, allows: bool) -> &Self {
        self.allows_lookup.set(allows);
        self
    }

    /// `compactCount` — `1.2k` for a count that does not fit into a slot. The game writes the others.
    pub fn compact_count(stack: &ItemStack) -> Option<String> {
        let count = i64::from(stack.count);
        (stack.count >= LONG_COUNT).then(|| TextFormattingUtil::format_compact(count, 3))
    }

    /// `getFullTooltipTexts` — what is said about the item, and then what the style says. A recipe viewer
    /// has the first itself, and asks without.
    pub fn tooltips(&self, with_item: bool) -> Vec<String> {
        let Some(own) = self.own.get() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if let Some(stack) = self.value().filter(|_| own.flag(P::SHOW_ITEM_TOOLTIPS)) {
            if with_item {
                lines = self.kit.game.item_tooltips(&stack);
            }
            if Self::compact_count(&stack).is_some() {
                let lang = self.kit.game.localization();
                lines.push(lang.format("ldlib.item.amount", &[&stack.count]));
            }
        }
        lines.extend(own.style().tooltips());
        lines
    }

    /// What to draw. `None` before it is an element.
    pub fn view(&self) -> Option<SlotView<ItemStack>> {
        let own = self.own.get()?;
        let preview = self.preview.borrow().clone();
        let backdrop = preview.is_some().then(|| texture(skin::HALF_WHITE));
        let area = (own.content_position(), own.content_size());
        Some(SlotView {
            backdrop,
            ..view(&own, preview.or_else(|| self.value()), |_| area)
        })
    }

    /// `setEditorItemDisplay`.
    fn show(&self, stack: Option<ItemStack>) {
        let stack = some_item(stack);
        self.shown.replace(stack.clone());
        if self.slot.borrow().is_none() {
            self.set_value(stack, false);
        }
    }
}

impl Bindable for ItemSlot {
    type Value = Option<ItemStack>;

    fn bound(&self) -> &Bound<Option<ItemStack>> {
        &self.stack
    }

    fn set_value(&self, stack: Option<ItemStack>, notify: bool) {
        let stack = some_item(stack);
        if stack == self.value() {
            return;
        }
        self.stack.replace(stack.clone());
        if let Some(slot) = self.slot() {
            slot.set(stack);
        }
        if notify {
            self.stack.notify();
        }
    }

    fn value(&self) -> Option<ItemStack> {
        self.slot()
            .map_or_else(|| self.stack.get(), |slot| slot.stack())
    }
}

impl Widget for ItemSlot {
    fn element_name(&self) -> &str {
        "item-slot"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        init_slot(element, skin::ITEM_SLOT);
        element.on(
            EventKind::UiChanged,
            method(element, |own: &Self, _| own.add_to_menu()),
        );
        element.on(EventKind::MouseDown, UIEvent::leave_to_game);
        element.on(
            EventKind::HoverTooltips,
            method(element, |own: &Self, event| {
                if own.value().is_some() {
                    event.tooltips = Some(own.tooltips(true));
                }
            }),
        );
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "SlotStyle",
            &[
                P::HOVER_OVERLAY,
                P::SLOT_OVERLAY,
                P::SHOW_SLOT_OVERLAY_ONLY_EMPTY,
                P::SHOW_ITEM_TOOLTIPS,
                P::IS_PLAYER_SLOT,
                P::ACCEPT_QUICK_MOVE,
                P::QUICK_MOVE_PRIORITY,
            ],
        )];
        STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        father.add(row::<Self, Option<ItemStack>>(
            element,
            ("EditorItemDisplay", Editor::Slot(Registry::Item)),
            None,
            |own| own.shown.borrow().clone(),
            Self::show,
        ));
        father.add(row::<Self, bool>(
            element,
            ("EditorAllowXEILookup", Editor::Toggle),
            true,
            |own| own.allows_lookup.get(),
            |own, allows| own.allows_lookup.set(allows),
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        if let Some(stack) = &*self.shown.borrow() {
            saved.insert("editorItemDisplay".to_owned(), json!(stack));
        }
        save_lookup(self.allows_lookup.get(), &mut saved);
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let stack = saved.get("editorItemDisplay").cloned().unwrap_or_default();
        self.show(serde_json::from_value(stack).ok());
        self.allows_lookup.set(load_lookup(saved));
    }

    /// `item` or `tag`, with `count` and `<components>`, and `allow-xei-lookup`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(allows) = xml.get_as_boolean("allow-xei-lookup") {
            self.allows_lookup.set(allows);
        }
        let stack = xml.item_stack(|tag| self.kit.game.first_item_of(tag));
        if stack.is_some() {
            self.show(stack);
        }
    }
}

// ---- fluids ----

type ContainerListener = Rc<dyn Fn(bool)>;

/// `FluidSlot`. Its value is the fluid in it.
pub struct FluidSlot {
    kit: Toolkit,
    own: Own,
    /// `amountLabel`, a [`TextElement`].
    pub label: UIElement,
    stack: Bound<Option<FluidStack>>,
    /// In millibuckets. With 0 a slot is full, whatever is in it.
    capacity: Cell<i32>,
    on_container: RefCell<Option<ContainerListener>>,
    /// `editorFluidDisplay`.
    shown: RefCell<Option<FluidStack>>,
    allows_lookup: Cell<bool>,
}

/// `FluidStack.isEmpty`.
pub(crate) fn some_fluid(stack: Option<FluidStack>) -> Option<FluidStack> {
    stack.filter(|stack| stack.amount > 0 && stack.id != "minecraft:empty")
}

/// `FluidStack.OPTIONAL_CODEC.encodeStart`, which is also how the renderer has a fluid. Null for none.
pub fn fluid_to_json(stack: Option<&FluidStack>) -> Value {
    let Some(stack) = stack else {
        return Value::Null;
    };
    let mut saved = Map::new();
    saved.insert("id".to_owned(), json!(stack.id));
    saved.insert("amount".to_owned(), json!(stack.amount));
    if !stack.components.is_empty() {
        saved.insert("components".to_owned(), json!(stack.components));
    }
    Value::Object(saved)
}

/// `FluidStack.OPTIONAL_CODEC.parse`. None for what is not one.
pub fn fluid_from_json(saved: &Value) -> Option<FluidStack> {
    let components = saved.get("components").and_then(Value::as_object);
    some_fluid(Some(FluidStack {
        id: saved.get("id")?.as_str()?.to_owned(),
        amount: i32::try_from(saved.get("amount")?.as_i64()?).ok()?,
        components: components.cloned().unwrap_or_default(),
    }))
}

impl FluidSlot {
    /// `new FluidSlot()`, with nothing in it.
    pub fn new(kit: &Toolkit) -> Self {
        let label = kit.element(TextElement::label(kit));
        label.add_class("__fluid-slot_amount-label__");
        label.layout().width(FULL).height(FULL);
        let style = label.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Bottom);
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Right);
        style.set(P::FONT_SIZE, 4.5);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            label,
            stack: Bound::default(),
            capacity: Cell::new(0),
            on_container: RefCell::default(),
            shown: RefCell::default(),
            allows_lookup: Cell::new(true),
        }
    }

    /// `getCapacity`.
    pub fn capacity(&self) -> i32 {
        self.capacity.get()
    }

    /// `setCapacity` — how much there is room for, in millibuckets.
    pub fn set_capacity(&self, capacity: i32) -> &Self {
        self.capacity.set(capacity.max(0));
        self
    }

    /// `tryClickContainer` — what a press does, given whether shift is held: fill what the player holds, or
    /// empty it into the tank. All of a stack with shift, and else one.
    pub fn on_container(&self, listener: impl Fn(bool) + 'static) -> &Self {
        self.on_container.replace(Some(Rc::new(listener)));
        self
    }

    /// `clickableIngredient`.
    pub fn lookup(&self) -> Option<FluidStack> {
        self.value().filter(|_| self.allows_lookup.get())
    }

    /// `setAllowXEILookup`.
    pub fn set_allow_lookup(&self, allows: bool) -> &Self {
        self.allows_lookup.set(allows);
        self
    }

    /// `getFluidAmountText` — `1.5B`, or nothing.
    fn show_amount(&self) {
        let text = self.value().map_or_else(Text::default, |stack| {
            let amount = i64::from(stack.amount);
            let amount = TextFormattingUtil::format_compact_buckets(amount, 3);
            Text::literal(format!("{amount}B"))
        });
        if let Some(label) = self.label.widget::<TextElement>() {
            label.set_text(text);
        }
    }

    /// `getFullTooltipTexts` — what is said about the fluid, and then what the style says. A recipe viewer
    /// has the name itself, and asks without.
    pub fn tooltips(&self, with_name: bool) -> Vec<String> {
        let Some(own) = self.own.get() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if own.flag(P::SHOW_FLUID_TOOLTIPS) {
            let (stack, lang) = (self.value(), self.kit.game.localization());
            let amount = stack.as_ref().map_or(0, |stack| stack.amount);
            let capacity = self.capacity().max(amount);
            let amount = lang.format("ldlib.fluid.amount", &[&amount, &capacity]);
            let amount = format!("{amount} {}", FluidHelper::UNIT);
            if let Some(stack) = &stack {
                let fluid = self.kit.game.fluid(stack);
                let name = fluid.as_ref().map(|fluid| fluid.name.clone());
                lines.extend(name.filter(|_| with_name));
                lines.push(amount);
                if let Some(fluid) = fluid {
                    let temperature = &fluid.temperature;
                    lines.push(lang.format("ldlib.fluid.temperature", &[temperature]));
                    let state = if fluid.is_gas {
                        "ldlib.fluid.state_gas"
                    } else {
                        "ldlib.fluid.state_liquid"
                    };
                    lines.push(lang.format(state, &[]));
                }
            } else {
                lines.push(lang.format("ldlib.fluid.empty", &[]));
                lines.push(amount);
            }
        }
        lines.extend(own.style().tooltips());
        lines
    }

    /// What to draw, `drawFluid` included: the fluid covers as much of the slot as it fills, from where
    /// `fill-direction` says. `None` before it is an element.
    pub fn view(&self) -> Option<SlotView<FluidStack>> {
        let own = self.own.get()?;
        Some(view(&own, self.value(), |stack| {
            let whole = self.capacity().max(stack.amount) as f32;
            let part = stack.amount as f32 / whole;
            let (start, size) = match own.keyword(P::FILL_DIRECTION) {
                FillDirection::LeftToRight => (Vec2::ZERO, Vec2::new(part, 1.0)),
                FillDirection::RightToLeft => (Vec2::new(1.0 - part, 0.0), Vec2::new(part, 1.0)),
                FillDirection::UpToDown => (Vec2::ZERO, Vec2::new(1.0, part)),
                FillDirection::DownToUp => (Vec2::new(0.0, 1.0 - part), Vec2::new(1.0, part)),
                FillDirection::AlwaysFull => (Vec2::ZERO, Vec2::ONE),
            };
            let room = own.content_size();
            (own.content_position() + start * room, size * room)
        }))
    }

    /// `setEditorFluidDisplay`.
    fn show(&self, stack: Option<FluidStack>) {
        self.shown.replace(some_fluid(stack.clone()));
        self.set_value(stack, false);
    }
}

impl Bindable for FluidSlot {
    type Value = Option<FluidStack>;

    fn bound(&self) -> &Bound<Option<FluidStack>> {
        &self.stack
    }

    fn set_value(&self, stack: Option<FluidStack>, notify: bool) {
        if !self.stack.replace(some_fluid(stack)) {
            return;
        }
        self.show_amount();
        if notify {
            self.stack.notify();
        }
    }
}

impl Widget for FluidSlot {
    fn element_name(&self) -> &str {
        "fluid-slot"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        init_slot(element, skin::RECT_DARK);
        element.add_child(&self.label);
        self.show_amount();
        element.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                let listener = own.on_container.borrow().clone();
                let listener = listener.filter(|_| event.current.is_active_in_hierarchy());
                if let Some(listener) = listener {
                    listener(event.modifiers.shift);
                }
            }),
        );
        element.on(
            EventKind::HoverTooltips,
            method(element, |own: &Self, event| {
                let lines = own.tooltips(true);
                event.tooltips = Some(lines).filter(|lines| !lines.is_empty());
            }),
        );
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "SlotStyle",
            &[
                P::HOVER_OVERLAY,
                P::SLOT_OVERLAY,
                P::SHOW_SLOT_OVERLAY_ONLY_EMPTY,
                P::FILL_DIRECTION,
                P::SHOW_FLUID_TOOLTIPS,
            ],
        )];
        STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        father.add(row::<Self, Value>(
            element,
            ("EditorFluidDisplay", Editor::Slot(Registry::Fluid)),
            Value::Null,
            |own| fluid_to_json(own.shown.borrow().as_ref()),
            |own, stack| own.show(fluid_from_json(&stack)),
        ));
        father.add(row::<Self, bool>(
            element,
            ("EditorAllowXEILookup", Editor::Toggle),
            true,
            |own| own.allows_lookup.get(),
            |own, allows| own.allows_lookup.set(allows),
        ));
        let range = ConfigNumber::range(0.0, i32::MAX.into());
        let number = NumberEditor::new(NumberType::Integer, Some(&range));
        father.add(row::<Self, i32>(
            element,
            ("Capacity", Editor::Number(number)),
            0,
            Self::capacity,
            |own, capacity| {
                own.set_capacity(capacity);
            },
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        if let Some(stack) = &*self.shown.borrow() {
            let stack = fluid_to_json(Some(stack));
            saved.insert("editorFluidDisplay".to_owned(), stack);
        }
        if self.capacity() != 0 {
            saved.insert("capacity".to_owned(), json!(self.capacity()));
        }
        save_lookup(self.allows_lookup.get(), &mut saved);
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let stack = saved.get("editorFluidDisplay").and_then(fluid_from_json);
        self.show(stack);
        let capacity = saved.get("capacity").and_then(Value::as_i64).unwrap_or(0);
        self.set_capacity(i32::try_from(capacity).unwrap_or(i32::MAX));
        self.allows_lookup.set(load_lookup(saved));
    }

    /// `fluid` with `amount` and `<components>`, `capacity`, and `allow-xei-lookup`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(capacity) = xml.get_as("capacity") {
            self.set_capacity(capacity);
        }
        if let Some(allows) = xml.get_as_boolean("allow-xei-lookup") {
            self.allows_lookup.set(allows);
        }
        let stack = xml.fluid_stack();
        if stack.is_some() {
            self.show(stack);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bind_source;
    use super::super::fixture::{Bench, SHIFT, click, of};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::gui::ui::widget::fixture::restyle;
    use crate::misc::{ItemHandler, ItemStackTransfer};

    fn water(amount: i32) -> FluidStack {
        FluidStack {
            id: "minecraft:water".to_owned(),
            amount,
            components: Map::new(),
        }
    }

    fn point_at(ui: &ModularUI, x: f32, y: f32) {
        ui.mouse_moved(Vec2::new(x, y));
        ui.settle();
    }

    #[test]
    fn a_slot_shows_what_is_somewhere_else() {
        let bench = Bench::new();
        let element = bench.tools.element(ItemSlot::new(&bench.tools));
        let slot = of::<ItemSlot>(&element);
        let inventory = Rc::new(RefCell::new(Some(ItemStack::of("minecraft:stone", 3))));
        let source = Rc::clone(&inventory);
        bind_source::<ItemSlot>(&element, move || source.borrow().clone());
        let ui = bench.show(&element);
        assert_eq!(slot.value(), Some(ItemStack::of("minecraft:stone", 3)));
        for empty in [
            Some(ItemStack::of("minecraft:stone", 0)),
            Some(ItemStack::of("minecraft:air", 5)),
            None,
        ] {
            inventory.replace(empty);
            ui.tick();
            assert_eq!(slot.value(), None);
            inventory.replace(Some(ItemStack::of("minecraft:dirt", 1)));
            ui.tick();
        }
        let heard = Rc::new(Cell::new(0));
        let count = Rc::clone(&heard);
        slot.on_change(move |_| count.set(count.get() + 1));
        slot.set_value(Some(ItemStack::of("minecraft:dirt", 1)), true);
        slot.set_value(None, true);
        slot.set_value(Some(ItemStack::of("minecraft:air", 1)), true);
        assert_eq!(heard.get(), 1);
    }

    #[test]
    fn a_slot_that_is_bound_has_what_is_in_the_inventory() {
        let bench = Bench::new();
        let element = bench.load(r#"<item-slot item="stone" count="3"/>"#);
        let slot = of::<ItemSlot>(&element);
        let items = Rc::new(ItemStackTransfer::new(2));
        slot.bind(ItemHandlerSlot::new(
            Rc::<ItemStackTransfer>::clone(&items),
            1,
        ));
        assert_eq!(slot.value(), None, "what a file shows is no item");
        let heard = Rc::new(Cell::new(0));
        let count = Rc::clone(&heard);
        slot.on_change(move |_| count.set(count.get() + 1));
        let dirt = |count| Some(ItemStack::of("minecraft:dirt", count));
        items.set_stack(1, dirt(2));
        assert_eq!((slot.value(), slot.lookup()), (dirt(2), dirt(2)));
        slot.set_value(dirt(2), true);
        assert_eq!(heard.get(), 0, "it is that already");
        slot.set_value(dirt(5), true);
        assert_eq!((items.stacks(), heard.get()), (vec![None, dirt(5)], 1));
        // Nor does it become one when the element is read again.
        slot.load(&element, &slot.save());
        assert_eq!(items.stacks(), [None, dirt(5)]);
    }

    #[test]
    fn a_press_is_left_to_the_game() {
        let bench = Bench::new();
        let around = bench.kit.element("", "padding-all: 10");
        let element = bench.tools.element(ItemSlot::new(&bench.tools));
        around.add_child(&element);
        let ui = bench.show(&around);
        let heard = Rc::new(Cell::new(false));
        let hears = Rc::clone(&heard);
        around.on(EventKind::MouseDown, move |_| hears.set(true));
        assert!(!ui.mouse_pressed(Vec2::new(15.0, 15.0), 0));
        assert!(!heard.get());
        assert!(ui.mouse_pressed(Vec2::new(5.0, 5.0), 0) && heard.get());
        let slot = of::<ItemSlot>(&element);
        assert_eq!(slot.menu_position(), Some(Vec2::splat(11.0)));
        around.remove_self();
        assert_eq!(slot.menu_position(), None);
    }

    #[test]
    fn a_slot_is_drawn_in_layers() {
        let bench = Bench::new();
        let element = bench.load(r#"<item-slot style="slot-overlay: #ff000001"/>"#);
        let slot = of::<ItemSlot>(&element);
        let ui = bench.show(&element);
        let area = (Vec2::ONE, Vec2::splat(16.0));
        let overlay = Some(Texture::fill(0xff00_0001_u32 as i32));
        let hover = Some(texture(skin::HALF_WHITE));
        let empty = SlotView {
            area,
            backdrop: None,
            overlay: overlay.clone(),
            stack: None,
            hover: None,
        };
        assert_eq!(slot.view(), Some(empty.clone()));
        let stone = ItemStack::of("minecraft:stone", 3);
        slot.set_value(Some(stone.clone()), true);
        point_at(&ui, 5.0, 5.0);
        let full = SlotView {
            overlay: None,
            stack: Some((stone, area)),
            hover: hover.clone(),
            ..empty.clone()
        };
        assert_eq!(slot.view(), Some(full.clone()));
        restyle(&element, "show-slot-overlay-only-empty: false");
        ui.settle();
        let covered = SlotView { overlay, ..full };
        assert_eq!(slot.view(), Some(covered.clone()));

        // While half of it is dragged away.
        let half = ItemStack::of("minecraft:stone", 1);
        slot.set_preview(Some(half.clone()));
        let dragged = SlotView {
            backdrop: hover,
            stack: Some((half, area)),
            ..covered.clone()
        };
        assert_eq!(slot.view(), Some(dragged));
        slot.set_preview(None);
        assert_eq!(slot.view(), Some(covered));
    }

    #[test]
    fn an_item_has_a_tooltip_and_a_long_count_a_short_form() {
        let bench = Bench::new();
        let element = bench.load(r#"<item-slot style="tooltips: more"/>"#);
        let slot = of::<ItemSlot>(&element);
        let ui = bench.show(&element);
        point_at(&ui, 5.0, 5.0);
        assert_eq!(ui.tooltips(), Some(vec!["more".to_owned()]), "of the style");
        slot.set_value(Some(ItemStack::of("a:b", 1234)), true);
        let amount = "ldlib.item.amount".to_owned();
        let lines = vec!["a:b".to_owned(), amount.clone(), "more".to_owned()];
        assert_eq!(ui.tooltips(), Some(lines));
        assert_eq!(slot.tooltips(false), [amount, "more".to_owned()]);
        restyle(&element, "show-item-tooltips: false");
        ui.settle();
        assert_eq!(slot.tooltips(true), ["more"]);
        let count = |count| ItemSlot::compact_count(&ItemStack::of("a:b", count));
        assert_eq!(count(999), None);
        assert_eq!(count(1234).as_deref(), Some("1.2k"));
    }

    #[test]
    fn slots_are_in_files_with_what_they_show() {
        let bench = Bench::new();
        let element = bench.load(r#"<item-slot item="stone" count="3" allow-xei-lookup="false"/>"#);
        let slot = of::<ItemSlot>(&element);
        let stone = Some(ItemStack::of("minecraft:stone", 3));
        assert_eq!((slot.value(), slot.lookup()), (stone.clone(), None));
        let copy = bench.copy(&element);
        let slot = of::<ItemSlot>(&copy);
        assert_eq!((slot.value(), slot.lookup()), (stone.clone(), None));
        assert_eq!(slot.set_allow_lookup(true).lookup(), stone);
        let gem = bench.load(r#"<item-slot tag="c:gems"/>"#);
        let diamond = Some(ItemStack::of("minecraft:diamond", 1));
        assert_eq!(of::<ItemSlot>(&gem).value(), diamond);
        let none = bench.load(r#"<item-slot tag="c:none"/>"#);
        assert_eq!(of::<ItemSlot>(&none).value(), None);
        // What code puts in is not in the file.
        of::<ItemSlot>(&none).set_value(diamond, false);
        assert_eq!(of::<ItemSlot>(&bench.copy(&none)).value(), None);

        let tank = bench.load(r#"<fluid-slot fluid="water" amount="250" capacity="1000"/>"#);
        let copy = bench.copy(&tank);
        let slot = of::<FluidSlot>(&copy);
        assert_eq!((slot.value(), slot.capacity()), (Some(water(250)), 1000));
        assert_eq!(slot.lookup(), Some(water(250)));
        assert_eq!(slot.set_allow_lookup(false).lookup(), None);
        let copy = bench.copy(&copy);
        assert_eq!(of::<FluidSlot>(&copy).lookup(), None);
        for broken in [
            json!(null),
            json!({}),
            json!({ "id": "a:b", "amount": 0 }),
            json!(5),
        ] {
            assert_eq!(fluid_from_json(&broken), None, "{broken}");
        }
    }

    #[test]
    fn a_tank_is_filled_from_one_side() {
        let bench = Bench::new();
        let element = bench.tools.element(FluidSlot::new(&bench.tools));
        let slot = of::<FluidSlot>(&element);
        slot.set_capacity(1000).set_value(Some(water(250)), true);
        let ui = bench.show(&element);
        let filled = |direction: &str| {
            restyle(&element, &format!("fill-direction: {direction}"));
            ui.settle();
            let ((x, y), (width, height)) = {
                let (at, size) = slot.view().unwrap().stack.unwrap().1;
                (at.into(), size.into())
            };
            [x, y, width, height]
        };
        assert_eq!(filled("left-to-right"), [1.0, 1.0, 4.0, 16.0]);
        assert_eq!(filled("right-to-left"), [13.0, 1.0, 4.0, 16.0]);
        assert_eq!(filled("up-to-down"), [1.0, 1.0, 16.0, 4.0]);
        assert_eq!(filled("down-to-up"), [1.0, 13.0, 16.0, 4.0]);
        assert_eq!(filled("always-full"), [1.0, 1.0, 16.0, 16.0]);
        // More than there is room for, and no word of how much that is.
        slot.set_value(Some(water(9000)), true);
        assert_eq!(filled("down-to-up"), [1.0, 1.0, 16.0, 16.0]);
        slot.set_capacity(-5).set_value(Some(water(1)), true);
        assert_eq!((slot.capacity(), filled("down-to-up")[3]), (0, 16.0));
        slot.set_value(None, true);
        assert_eq!(slot.view().unwrap().stack, None);
    }

    #[test]
    fn a_fluid_says_how_much_it_is() {
        let bench = Bench::new();
        let element = bench.tools.element(FluidSlot::new(&bench.tools));
        let slot = of::<FluidSlot>(&element);
        let ui = bench.show(&element);
        let label = || of::<TextElement>(&slot.label).value();
        assert_eq!(label(), Text::default());
        slot.set_value(Some(water(1500)), true);
        assert_eq!(label(), Text::literal("1.5B"));
        slot.set_value(Some(water(250)), true);
        assert_eq!(label(), Text::literal("250mB"));
        point_at(&ui, 5.0, 5.0);
        let lines = [
            "minecraft:water",
            "ldlib.fluid.amount mB",
            "ldlib.fluid.temperature",
            "ldlib.fluid.state_liquid",
        ];
        assert_eq!(ui.tooltips().unwrap(), lines);
        assert_eq!(slot.tooltips(false), lines[1..]);
        slot.set_value(None, true);
        assert_eq!(label(), Text::default());
        let empty = ["ldlib.fluid.empty", "ldlib.fluid.amount mB"];
        assert_eq!(slot.tooltips(true), empty);

        let pressed = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&pressed);
        slot.on_container(move |is_shift| log.borrow_mut().push(is_shift));
        click(&ui, 5.0, 5.0);
        ui.set_modifiers(SHIFT);
        click(&ui, 5.0, 5.0);
        element.set_active(false);
        click(&ui, 5.0, 5.0);
        assert_eq!(pressed.take(), [false, true]);
    }
}
