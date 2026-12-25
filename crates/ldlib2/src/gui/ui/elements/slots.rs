//! `elements.inventory.InventorySlots` — the player's inventory: three rows of nine, and the hotbar.
//!
//! Each is an [`ItemSlot`] with nothing in it until [`InventorySlots::bind`] has it look into an inventory.
//! Java does that when the element enters the UI of a menu, with the inventory of whoever has it open. Here
//! whoever makes the UI is given that [player](crate::gui::holder::MenuPlayer). For another element in place
//! of the slots there is [`InventorySlots::set_slot`].

use std::cell::RefCell;
use std::rc::Rc;

use taffy::{AlignContent, FlexDirection};

use super::super::style::properties::PropertyRegistry as P;
use super::super::widget::{UIElement, Widget};
use super::Toolkit;
use super::stacks::ItemSlot;
use crate::gui::slot::ItemHandlerSlot;
use crate::misc::ItemHandler;

/// How many slots are in a row.
const COLUMNS: usize = 9;
/// How many rows there are besides the hotbar.
const ROWS: usize = 3;

/// `InventorySlots`.
pub struct InventorySlots {
    kit: Toolkit,
    /// `rows`, from the top.
    pub rows: [UIElement; ROWS],
    /// `hotbar`.
    pub hotbar: UIElement,
    /// By their number: the hotbar, and then the rows.
    slots: RefCell<Vec<UIElement>>,
}

impl InventorySlots {
    /// `new InventorySlots()`.
    pub fn new(kit: &Toolkit) -> Self {
        let row = || {
            let row = kit.part("__inventory_row__");
            let layout = row.layout();
            layout.flex_direction(FlexDirection::Row);
            layout.justify_content(Some(AlignContent::Center));
            row
        };
        let hotbar = row();
        hotbar.add_class("__inventory_hotbar__");
        hotbar.layout().margin_top(5.0);
        let slots = Self {
            kit: kit.clone(),
            rows: std::array::from_fn(|_| row()),
            hotbar,
            slots: RefCell::default(),
        };
        let kit = kit.clone();
        slots.set_slot(move |_| kit.element(ItemSlot::new(&kit)));
        slots
    }

    /// `onModularUIChanged` — binds each slot to its number in `inventory`.
    pub fn bind(&self, inventory: &Rc<dyn ItemHandler>) -> &Self {
        for (index, slot) in self.slots.borrow().iter().enumerate() {
            if let Some(slot) = slot.widget::<ItemSlot>() {
                slot.bind(ItemHandlerSlot::new(Rc::clone(inventory), index));
            }
        }
        self
    }

    /// `new Row()` — has `make` make every slot anew. Each gets the id `inventory_0` and so on, and the
    /// property `is-player-slot`.
    pub fn set_slot(&self, make: impl Fn(usize) -> UIElement) -> &Self {
        for row in self.rows.iter().chain([&self.hotbar]) {
            row.clear_children();
        }
        let slots = (0..COLUMNS * (ROWS + 1)).map(|index| {
            let slot = make(index);
            slot.set_id(&format!("inventory_{index}"));
            slot.style().set(P::IS_PLAYER_SLOT, true);
            let row = match index / COLUMNS {
                0 => &self.hotbar,
                row => &self.rows[row - 1],
            };
            row.add_child(&slot);
            slot.mark_as_internal();
            slot
        });
        let slots = slots.collect();
        self.slots.replace(slots);
        self
    }

    /// `apply` — every slot, by its number in the inventory.
    pub fn slots(&self) -> Vec<UIElement> {
        self.slots.borrow().clone()
    }
}

impl Widget for InventorySlots {
    fn element_name(&self) -> &str {
        "inventory-slots"
    }

    fn init(&self, element: &UIElement) {
        let inventory = self.kit.part("__inventory_main__");
        for row in &self.rows {
            inventory.add_child(row);
        }
        element.add_child(&inventory);
        element.add_child(&self.hotbar);
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, of};
    use super::super::{Bindable, ReadStyle, bind_source};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;
    use crate::misc::ItemStackTransfer;
    use crate::utils::data::ItemStack;
    use glam::Vec2;

    #[test]
    fn the_hotbar_is_first_and_at_the_bottom() {
        let bench = Bench::new();
        let element = bench.load("<inventory-slots/>");
        restyle(&element, "width: 162");
        let ui = bench.show(&element);
        let slots = of::<InventorySlots>(&element).slots();
        assert_eq!(slots.len(), 36);
        let place = |index: usize| {
            let slot = element.find(&format!("inventory_{index}")).unwrap();
            assert_eq!(slot, slots[index]);
            assert!(slot.flag(P::IS_PLAYER_SLOT));
            slot.position()
        };
        assert_eq!(place(9), Vec2::ZERO);
        assert_eq!(place(17), Vec2::new(144.0, 0.0));
        assert_eq!(place(35), Vec2::new(144.0, 36.0));
        assert_eq!(place(0), Vec2::new(0.0, 59.0));
        assert!(slots.iter().all(|slot| slot.widget::<ItemSlot>().is_some()));

        let own = of::<InventorySlots>(&element);
        own.set_slot(|index| {
            let slot = bench.kit.element("", "width: 10; height: 10");
            slot.add_class(if index < 9 { "quick" } else { "stored" });
            slot
        });
        ui.settle();
        assert_eq!(element.select(".quick").len(), 9);
        assert_eq!(own.hotbar.children(), own.slots()[..9]);
        assert_eq!(
            own.slots()[9].position(),
            Vec2::new(36.0, 0.0),
            "in the middle"
        );
    }

    #[test]
    fn slots_are_bound_to_their_number_in_an_inventory() {
        let bench = Bench::new();
        let element = bench.load("<inventory-slots/>");
        let own = of::<InventorySlots>(&element);
        let items = Rc::new(ItemStackTransfer::new(36));
        items.set_stack(35, Some(ItemStack::of("a:b", 1)));
        let inventory: Rc<dyn ItemHandler> = items;
        own.bind(&inventory);
        for (index, slot) in own.slots().iter().enumerate() {
            let slot = of::<ItemSlot>(slot);
            assert_eq!(slot.value(), inventory.stack(index));
            assert_eq!(slot.slot().unwrap().index(), index);
        }
    }

    #[test]
    fn slots_show_what_is_at_their_number() {
        let bench = Bench::new();
        let element = bench.load("<inventory-slots/>");
        let own = of::<InventorySlots>(&element);
        let kit = bench.tools.clone();
        own.set_slot(move |index| {
            let slot = kit.element(ItemSlot::new(&kit));
            let count = index as i32;
            bind_source::<ItemSlot>(&slot, move || Some(ItemStack::of("a:b", count)));
            slot
        });
        let slots = own.slots();
        let item = |index: usize| of::<ItemSlot>(&slots[index]).value();
        assert_eq!((item(0), item(35)), (None, Some(ItemStack::of("a:b", 35))));
    }
}
