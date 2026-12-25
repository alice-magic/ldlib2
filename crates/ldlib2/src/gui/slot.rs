//! `com.lowdragmc.lowdraglib2.gui.slot` — a place in a menu that an item can be in.
//!
//! In Minecraft a `Slot` is a number in a `Container`, and mods extend it. `ItemHandlerSlot` does so to look into
//! an `IItemHandlerModifiable`. Here that is an [`ItemHandler`], which a host implements for the game's own chests
//! and the player's inventory, so there is one kind of container, and [`ItemHandlerSlot`] is the only slot. What a
//! subclass would say is said by the handler, or by [`with_can_place`](ItemHandlerSlot::with_can_place) and
//! [`with_can_take`](ItemHandlerSlot::with_can_take).
//!
//! # What was dropped
//!
//! - `LocalSlot`, for an element that shows an amount and has no inventory. That is an
//!   [`ItemSlot`](super::ui::elements::stacks::ItemSlot) no slot was [bound](super::ui::elements::stacks::ItemSlot::bind)
//!   to: it keeps the stack itself, however large.
//! - `getMaxStackSize(stack)`, which only the game's click asks for. It empties the slot, tries to insert, and puts
//!   back what was there, and whoever listens to the handler hears of both. A host has [`ItemHandler::slot_limit`],
//!   and knows itself how many of an item go together.
//! - `onQuickCraft`, which does nothing, and the place on the screen, which is
//!   [`ItemSlot::menu_position`](super::ui::elements::stacks::ItemSlot::menu_position).
//!
//! # Deviations
//!
//! - [`safe_insert`](ItemHandlerSlot::safe_insert) is one [`ItemHandler::insert`]. Java works out how much fits,
//!   with the method above, and then sets the stack. The handler is asked for the same thing, and has the last word.
//! - A slot with more in it than it holds takes nothing. In Java it takes less than nothing: what is too much goes
//!   back to where the stack came from.

use std::rc::Rc;

use super::holder::MenuPlayer;
use super::sync::value::Hooks;
use super::ui::elements::stacks::some_item;
use crate::misc::{Filter, ItemHandler};
use crate::syncdata::Subscription;
use crate::utils::data::ItemStack;

/// `Predicate<Player>`.
type TakeFilter = Rc<dyn Fn(Option<&dyn MenuPlayer>) -> bool>;

/// `ItemHandlerSlot` — a number in an [`ItemHandler`], and who may do what there.
pub struct ItemHandlerSlot {
    handler: Rc<dyn ItemHandler>,
    index: usize,
    can_place: Option<Filter<ItemStack>>,
    can_take: Option<TakeFilter>,
    changed: Hooks<()>,
}

impl ItemHandlerSlot {
    /// `new ItemHandlerSlot(itemHandler, index)`.
    pub fn new(handler: Rc<dyn ItemHandler>, index: usize) -> Self {
        Self {
            handler,
            index,
            can_place: None,
            can_take: None,
            changed: Hooks::default(),
        }
    }

    /// `setCanPlace` — what may be put in, if the handler takes it too.
    pub fn with_can_place(mut self, can_place: impl Fn(&ItemStack) -> bool + 'static) -> Self {
        self.can_place = Some(Rc::new(can_place));
        self
    }

    /// `setCanTake` — who may take something out, if the handler gives it. It may be nobody in particular.
    pub fn with_can_take(
        mut self,
        can_take: impl Fn(Option<&dyn MenuPlayer>) -> bool + 'static,
    ) -> Self {
        self.can_take = Some(Rc::new(can_take));
        self
    }

    /// `addChangeListener` — called when something was changed through this slot, and not when the handler was
    /// changed by somebody else.
    pub fn on_change(&self, listener: impl Fn() + 'static) -> Subscription {
        self.changed.add(move |()| listener())
    }

    /// `getItemHandler`.
    pub fn handler(&self) -> &Rc<dyn ItemHandler> {
        &self.handler
    }

    /// `getContainerSlot` — its number in the [handler](Self::handler). In a menu it has another.
    pub fn index(&self) -> usize {
        self.index
    }

    /// `getItem`.
    pub fn stack(&self) -> Option<ItemStack> {
        some_item(self.handler.stack(self.index))
    }

    /// `set` and `setByPlayer` — whatever it is, and whatever was there.
    pub fn set(&self, stack: Option<ItemStack>) {
        if self.handler.set_stack(self.index, some_item(stack)) {
            self.changed.call(&());
        }
    }

    /// `remove` — takes out up to so many.
    pub fn take(&self, amount: i32) -> Option<ItemStack> {
        let taken = some_item(self.handler.extract(self.index, amount, false))?;
        self.changed.call(&());
        Some(taken)
    }

    /// `mayPlace`.
    pub fn may_place(&self, stack: &ItemStack) -> bool {
        some_item(Some(stack.clone())).is_some()
            && self.can_place.as_ref().is_none_or(|can| can(stack))
            && self.handler.is_valid(self.index, stack)
    }

    /// `mayPickup` — false for an empty slot as well.
    pub fn may_pickup(&self, player: Option<&dyn MenuPlayer>) -> bool {
        self.can_take.as_ref().is_none_or(|can| can(player))
            && some_item(self.handler.extract(self.index, 1, true)).is_some()
    }

    /// `safeInsert` — puts in as much as fits, next to the same or into nothing. Returns the rest.
    pub fn safe_insert(&self, stack: ItemStack) -> Option<ItemStack> {
        if !self.may_place(&stack) {
            return some_item(Some(stack));
        }
        let given = stack.count;
        let rest = some_item(self.handler.insert(self.index, stack, false));
        if rest.as_ref().map_or(0, |rest| rest.count) != given {
            self.changed.call(&());
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::gui::holder::fixture::TestPlayer;
    use crate::misc::ItemStackTransfer;

    fn stone(count: i32) -> Option<ItemStack> {
        Some(ItemStack::of("minecraft:stone", count))
    }

    /// The second slot of two, and how often it said that it changed.
    fn slot(
        stack: Option<ItemStack>,
        with: impl Fn(ItemHandlerSlot) -> ItemHandlerSlot,
    ) -> (ItemHandlerSlot, Rc<Cell<usize>>) {
        let handler = Rc::new(ItemStackTransfer::of(vec![None, stack]));
        let slot = with(ItemHandlerSlot::new(handler, 1));
        let heard = Rc::new(Cell::new(0));
        let count = Rc::clone(&heard);
        slot.on_change(move || count.set(count.get() + 1));
        (slot, heard)
    }

    #[test]
    fn a_stack_goes_in_as_far_as_there_is_room() {
        let (slot, heard) = slot(stone(60), |slot| slot);
        assert_eq!(
            slot.safe_insert(ItemStack::of("minecraft:stone", 10)),
            stone(6)
        );
        assert_eq!((slot.stack(), heard.get()), (stone(64), 1));
        assert_eq!(
            slot.safe_insert(ItemStack::of("minecraft:stone", 6)),
            stone(6)
        );
        let dirt = ItemStack::of("minecraft:dirt", 1);
        assert_eq!(
            slot.safe_insert(dirt.clone()),
            Some(dirt),
            "something else is there"
        );
        assert_eq!(slot.safe_insert(ItemStack::of("minecraft:stone", 0)), None);
        assert_eq!(heard.get(), 1, "nothing changed since");

        assert_eq!(slot.take(4), stone(4));
        assert_eq!(slot.take(0), None);
        assert_eq!((slot.stack(), heard.get()), (stone(60), 2));
        slot.set(None);
        assert_eq!(slot.safe_insert(ItemStack::of("minecraft:stone", 64)), None);
        assert_eq!((slot.stack(), heard.get()), (stone(64), 4));
        // The handler has two slots, and the other was never meant.
        assert_eq!((slot.index(), slot.handler().stack(0)), (1, None));
    }

    #[test]
    fn a_slot_that_holds_too_much_takes_nothing_and_loses_nothing() {
        let (slot, heard) = slot(stone(99), |slot| slot);
        assert_eq!(
            slot.safe_insert(ItemStack::of("minecraft:stone", 5)),
            stone(5)
        );
        assert_eq!((slot.stack(), heard.get()), (stone(99), 0));
    }

    #[test]
    fn who_may_put_in_and_who_may_take_out_is_asked() {
        let (output, heard) = slot(stone(3), |slot| slot.with_can_place(|_| false));
        assert!(!output.may_place(&ItemStack::of("minecraft:stone", 1)));
        assert_eq!(
            output.safe_insert(ItemStack::of("minecraft:stone", 1)),
            stone(1)
        );
        assert_eq!(heard.get(), 0);
        assert!(output.may_pickup(None), "whoever that is");

        let player = TestPlayer::new(false);
        let (own, _) = slot(stone(3), |slot| {
            slot.with_can_take(|player| player.is_some())
        });
        assert!(own.may_pickup(Some(&*player)) && !own.may_pickup(None));
        own.set(None);
        assert!(!own.may_pickup(Some(&*player)), "there is nothing");
        assert!(!own.may_place(&ItemStack::of("minecraft:air", 1)));
    }

    #[test]
    fn a_number_the_handler_does_not_have_is_an_empty_slot() {
        let slot = ItemHandlerSlot::new(Rc::new(ItemStackTransfer::new(1)), 7);
        slot.on_change(|| panic!("nothing can change there"));
        slot.set(stone(1));
        assert_eq!((slot.stack(), slot.take(1)), (None, None));
        assert_eq!(
            slot.safe_insert(ItemStack::of("minecraft:stone", 1)),
            stone(1)
        );
        assert!(!slot.may_pickup(None));
    }
}
