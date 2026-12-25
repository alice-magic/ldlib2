//! `com.lowdragmc.lowdraglib2.gui.holder` and `gui.event` — the menu that has a UI on both sides, and what shows it.
//!
//! # What a container is without Minecraft
//!
//! `AbstractContainerMenu` is three things: a list of slots, what a click does to them, and the packets that keep
//! two of them the same. `ModularUIContainerMenu` changes one of them, what a click with shift does. So
//!
//! - **the list is here**: a [`ModularUIContainerMenu`] has [`ItemHandlerSlot`]s, which any
//!   [`ItemHandler`] can be behind;
//! - **shift-click is here**: [`quick_move`](ModularUIContainerMenu::quick_move);
//! - **the rest is the game's**. What is carried, dragging a stack over slots, throwing it, and the packets for all
//!   that are not in the Java either.
//!
//! The host has two traits to implement: [`ItemHandler`], which was there before, for its inventories, and
//! [`MenuPlayer`], for who has the menu open.
//!
//! The two others that offer themselves are worse. With a trait for the *menu*, `quickMoveStack` would work on
//! slots of the host's, and a test of it would be one of the slots a test makes up. With all of
//! `AbstractContainerMenu` in here there would be a second copy of the game's rules for a click, to be wrong in its
//! own way, that a host with a game has no use for.
//!
//! What it costs: a host has every slot twice, here and in its own menu, and has to keep the
//! [order](ModularUIContainerMenu::slots). And whatever Minecraft has a subclass of `Slot` for, as the result of an
//! anvil, has to be an [`ItemHandler`] before it can be in a UI.
//!
//! # What a host does
//!
//! | When | Call | In Java |
//! |---|---|---|
//! | a UI is to be opened, on the server | [`LDMenuTypes::open`](super::factory::LDMenuTypes::open), then connects [the manager](super::sync::UISyncManager::connect) | `ServerPlayer.openMenu` |
//! | that arrives | [`LDMenuTypes::read`](super::factory::LDMenuTypes::read), the same, and [`Client::open_menu`](crate::client::Client::open_menu) | `MenuType.create`, `MenuScreens` |
//! | the game's menu is made, and in every tick after | gives it a slot for each new one of [`slots`](ModularUIContainerMenu::slots), at its [`menu_position`](ItemSlot::menu_position), and does not draw it | `addSlot`, `renderSlot` |
//! | the contents of a slot arrive | [`ItemHandlerSlot::set`] of the one with that number | `AbstractContainerMenu.setItem` |
//! | every tick, on the server | [`tick_server`](ModularUIContainerMenu::tick_server). A client's screen ticks with [`Client::tick`](crate::client::Client::tick) | `broadcastChanges`, `stillValid` |
//! | a slot is clicked with shift, on the server | [`quick_move`](ModularUIContainerMenu::quick_move). Horizon has no menu to call and gives the stack: [`insert`](ModularUIContainerMenu::insert) | `quickMoveStack` |
//! | a packet of a UI arrives | [`UiPacket::execute`](crate::networking::UiPacket::execute), with the menu | the same |
//!
//! A slot is [clicked](ModularUIContainerMenu::hovered_slot) if it is under the pointer, and anything else of the UI
//! is no click next to the menu, which would throw what is carried: that is
//! [`ModularUI::hovered`] being nothing.
//!
//! # What became of the classes
//!
//! | Java | Here |
//! |---|---|
//! | `ModularUIContainerMenu` | [`ModularUIContainerMenu`] |
//! | `IContainerUIHolder` | [`ContainerUIHolder`], next to the menu that asks it |
//! | `IUISyncManagerHolder` | [`UISyncManagerHolder`], which a menu and a [`ModularUI`] are |
//! | `IModularUIHolder`, `IModularUIHolderMenu`, `IItemSlotHolderMenu` | the menu itself: [`ui`](ModularUIContainerMenu::ui), [`item_slot`](ModularUIContainerMenu::item_slot) |
//! | `ModularUIScreen` | [`Client::open_screen`](crate::client::Client::open_screen) |
//! | `ModularUIContainerScreen` | [`Client::open_menu`](crate::client::Client::open_menu). As large as the UI's root, and where that is |
//! | `ContainerMenuEvent.Create` | [`LDMenuTypes::on_create`](super::factory::LDMenuTypes::on_create). It is told the menu, which knows its [player](ModularUIContainerMenu::player) |
//! | `DebugScreen` | [`debug`] |
//!
//! The three interfaces are there because a mixin has *every* menu of the game implement them, and a field for a UI
//! that may be missing. That is why the Java casts `this` to one. A menu here is one with a UI, so there is nothing
//! to ask and nothing to cast. For a UI over a menu of the game's own a host makes one of these, by the number of
//! that, over an [`ItemHandler`] of what is in it.
//!
//! # Who a shift-click may reach
//!
//! `is-player-slot`, `accept-quick-move` and `quick-move-priority` are style properties of an [`ItemSlot`], as in
//! Java, and stay there: a stylesheet can set them. So the element is kept with the slot, and asked when a stack is
//! to go somewhere. Two things are as in Java and may surprise. A server applies stylesheets when an element enters
//! the UI and not after that, so a class that is added later says nothing there. And a slot whose element left the UI
//! can still be reached, by what was set from code alone. Hide it, or have it take nothing, by
//! [`with_can_place`](ItemHandlerSlot::with_can_place).
//!
//! # Deviations
//!
//! - [`quick_move`](ModularUIContainerMenu::quick_move) says whether something moved. Java always returns the empty
//!   stack, which tells the game not to call it again.
//! - A number no slot has moves nothing. Java throws.
//! - A slot in the UI twice, once on either side, moves into itself, and has what it had.
//! - Moving into a slot that only shows an item, `FakeSlot`, is commented out in Java and not here at all.

pub mod debug;

use std::cmp::Reverse;
use std::rc::Rc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::slot::ItemHandlerSlot;
use super::sync::{UISyncManager, UISyncManagerHolder};
use super::ui::elements::ReadStyle;
use super::ui::elements::stacks::ItemSlot;
use super::ui::style::properties::PropertyRegistry as P;
use super::ui::widget::{ModularUI, UI, UIElement};
use crate::math::Size;
use crate::misc::{ItemHandler, Stack};
use crate::utils::data::{BlockPos, BlockState, ItemStack};

/// `InteractionHand`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Hand {
    /// `MAIN_HAND`.
    MainHand,
    /// `OFF_HAND`.
    OffHand,
}

/// `Player` — what a menu, and what opens one, asks about whoever has it open. A host implements it, on both sides.
pub trait MenuPlayer {
    /// `getUUID`.
    fn id(&self) -> Uuid;

    /// `level().isClientSide`.
    fn is_remote(&self) -> bool;

    /// `getInventory`, the 36 slots that are not armour: the hotbar, and then the rows. It has to be the same one
    /// every time, for a slot is the player's if it is in *this*.
    fn inventory(&self) -> Rc<dyn ItemHandler>;

    /// `getItemInHand`.
    fn held_item(&self, _hand: Hand) -> Option<ItemStack> {
        None
    }

    /// `setItemInHand`. False when it cannot be done.
    fn set_held_item(&self, _hand: Hand, _stack: Option<ItemStack>) -> bool {
        false
    }

    /// `level().getBlockState`. `None` where nothing is loaded.
    fn block_state(&self, _pos: BlockPos) -> Option<BlockState> {
        None
    }
}

/// `IContainerUIHolder` — what a menu is about. A closure that makes a UI is one, and is `PlayerUIHolder`.
pub trait ContainerUIHolder {
    /// `createUI`. It is called on both sides, which have to come to the same elements.
    fn create_ui(&self, player: &Rc<dyn MenuPlayer>) -> UI;

    /// `isStillValid` — whether the menu may stay open.
    fn is_still_valid(&self, _player: &dyn MenuPlayer) -> bool {
        true
    }
}

impl<F: Fn(&Rc<dyn MenuPlayer>) -> UI> ContainerUIHolder for F {
    fn create_ui(&self, player: &Rc<dyn MenuPlayer>) -> UI {
        self(player)
    }
}

/// `ModularUIContainerMenu` — a UI on one of its two sides, and the slots in it. See [the module](self).
pub struct ModularUIContainerMenu {
    /// `containerId`, by which the two sides know each other.
    pub container_id: i32,
    player: Rc<dyn MenuPlayer>,
    holder: Rc<dyn ContainerUIHolder>,
    inventory: Rc<dyn ItemHandler>,
    ui: ModularUI,
}

impl ModularUIContainerMenu {
    /// `new ModularUIContainerMenu(menuType, windowID, inventory, uiHolder)`.
    pub fn new(
        container_id: i32,
        player: &Rc<dyn MenuPlayer>,
        holder: Rc<dyn ContainerUIHolder>,
    ) -> Self {
        let ui = ModularUI::new(holder.create_ui(player), Instant::now());
        // `setMenu`: from here on the elements are in it, and what they sync has a number. A server never has a
        // screen, and a client gives it the size of its own later.
        ui.root().set_focusable(true);
        ui.init(Size::ZERO);
        Self {
            container_id,
            inventory: player.inventory(),
            player: Rc::clone(player),
            holder,
            ui,
        }
    }

    /// `getModularUI`.
    pub fn ui(&self) -> &ModularUI {
        &self.ui
    }

    /// `inventory.player` — who has it open.
    pub fn player(&self) -> &Rc<dyn MenuPlayer> {
        &self.player
    }

    /// `stillValid`.
    pub fn is_still_valid(&self) -> bool {
        self.holder.is_still_valid(&*self.player)
    }

    /// `broadcastChanges`, and then `stillValid`, as `ServerPlayer.tick` has them — once per tick on the server.
    /// False when the game should close the menu.
    #[must_use = "a menu that is no longer valid has to be closed"]
    pub fn tick_server(&self) -> bool {
        self.ui.tick_server();
        self.is_still_valid()
    }

    // ---- slots ----

    /// `slots`, by their numbers, which are the same on both sides. One stays when its element is gone, and new
    /// ones are at the end.
    pub fn slots(&self) -> Vec<Rc<ItemHandlerSlot>> {
        let slots = self.ui.sync_manager().slots().into_iter();
        slots.map(|(slot, _)| slot).collect()
    }

    /// `getItemSlot` — the element of the slot with that number.
    pub fn item_slot(&self, index: usize) -> Option<UIElement> {
        let slot = self.ui.sync_manager().slots().into_iter().nth(index);
        slot.map(|(_, element)| element)
    }

    /// `isHovering` — the number of the slot that is under the pointer.
    pub fn hovered_slot(&self) -> Option<usize> {
        let slot = self.ui.hovered()?.widget::<ItemSlot>()?.slot()?;
        self.slots().iter().position(|own| Rc::ptr_eq(own, &slot))
    }

    /// `isPlayerSideSlot` — whether it is the player's own: in their inventory, or said to be.
    fn is_player_side(&self, slot: &ItemHandlerSlot, element: &UIElement) -> bool {
        Rc::ptr_eq(slot.handler(), &self.inventory) || element.flag(P::IS_PLAYER_SLOT)
    }

    /// `quickMoveStack` — a shift-click on the slot with that number: what is in it goes to the other side, or as
    /// much of it as has room there. True when anything did. A client waits to be told.
    pub fn quick_move(&self, index: usize) -> bool {
        if self.player.is_remote() {
            return false;
        }
        let clicked = self.ui.sync_manager().slots().into_iter().nth(index);
        let Some((slot, element)) = clicked else {
            return false;
        };
        if !slot.may_pickup(Some(&*self.player)) {
            return false;
        }
        let Some(stack) = slot.stack() else {
            return false;
        };
        let rest = self.insert(stack.clone(), self.is_player_side(&slot, &element));
        let moved = stack.count - rest.map_or(0, |rest| rest.count);
        if moved > 0 {
            // Not the rest, for where it went may have changed what is here: something that gives change does.
            let left = slot.stack().and_then(|now| {
                if now.is_same(&stack) {
                    now.with_amount(now.count - moved)
                } else {
                    Some(now)
                }
            });
            slot.set(left);
        }
        moved > 0
    }

    /// `performQuickMoveStack` — puts a stack into the slots of the other side: those with the highest
    /// `quick-move-priority` first, and all that have some of it before any that is empty. Returns the rest.
    pub fn insert(&self, stack: ItemStack, is_from_player: bool) -> Option<ItemStack> {
        let destinations = self.destinations(&stack, is_from_player);
        let mut rest = Some(stack);
        for is_filled in [true, false] {
            for slot in &destinations {
                // Asked now, for an empty one may have been filled by the last.
                if slot.stack().is_some() == is_filled {
                    rest = slot.safe_insert(rest?);
                }
            }
        }
        rest
    }

    /// `getQuickMoveDestinationSlots`, `isValidQuickMoveDestination` and `getQuickMovePriority`.
    fn destinations(&self, stack: &ItemStack, is_from_player: bool) -> Vec<Rc<ItemHandlerSlot>> {
        let mut slots = self.ui.sync_manager().slots();
        slots.retain(|(slot, element)| {
            self.is_player_side(slot, element) != is_from_player
                && element.flag(P::ACCEPT_QUICK_MOVE)
                && slot.may_place(stack)
        });
        slots.sort_by_key(|(_, element)| Reverse(element.int(P::QUICK_MOVE_PRIORITY)));
        slots.into_iter().map(|(slot, _)| slot).collect()
    }
}

impl UISyncManagerHolder for ModularUIContainerMenu {
    fn sync_manager(&self) -> Option<UISyncManager> {
        Some(self.ui.sync_manager().clone())
    }
}

/// A player to try menus with.
#[cfg(test)]
pub(crate) mod fixture;

#[cfg(test)]
mod tests;
