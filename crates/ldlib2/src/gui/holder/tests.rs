use std::cell::{Cell, RefCell};
use std::time::Instant;

use glam::Vec2;

use super::fixture::TestPlayer;
use super::*;
use crate::client::fixture::client;
use crate::gui::sync::SyncValue;
use crate::gui::ui::elements::Bindable;
use crate::gui::ui::elements::fixture::{Bench, of};
use crate::gui::ui::elements::slots::InventorySlots;
use crate::gui::ui::style::engine::Stylesheet;
use crate::gui::ui::widget::fixture::restyle;
use crate::misc::ItemStackTransfer;
use crate::networking::UiPacket;

/// The first of the slots that are the player's, in [`Machine::open`].
const PLAYER: usize = 4;

fn some(id: &str, count: i32) -> Option<ItemStack> {
    Some(ItemStack::of(id, count))
}

fn stone(count: i32) -> Option<ItemStack> {
    some("minecraft:stone", count)
}

/// Four slots, `machine_0` to `machine_3`, over the inventory of whoever looks.
struct Machine {
    bench: Bench,
    items: Rc<ItemStackTransfer>,
    player: Rc<TestPlayer>,
}

impl Machine {
    fn new() -> Self {
        Self {
            bench: Bench::new(),
            items: Rc::new(ItemStackTransfer::new(4)),
            player: TestPlayer::new(false),
        }
    }

    fn handler(&self) -> Rc<dyn ItemHandler> {
        Rc::<ItemStackTransfer>::clone(&self.items)
    }

    /// `styles` are of the four slots, and those that are missing have none.
    fn open(&self, styles: &[&str], lss: &str) -> ModularUIContainerMenu {
        self.open_with(styles, lss, |slot| slot)
    }

    fn open_with(
        &self,
        styles: &[&str],
        lss: &str,
        with: impl Fn(ItemHandlerSlot) -> ItemHandlerSlot,
    ) -> ModularUIContainerMenu {
        let tools = &self.bench.tools;
        let root = self.bench.kit.element("root", "width: 180; height: 120");
        for index in 0..4 {
            let element = tools.element(ItemSlot::new(tools));
            element.set_id(&format!("machine_{index}"));
            restyle(&element, styles.get(index).unwrap_or(&""));
            let slot = with(ItemHandlerSlot::new(self.handler(), index));
            of::<ItemSlot>(&element).bind(slot);
            root.add_child(&element);
        }
        let player = TestPlayer::of(&self.player);
        let inventory = tools.element(InventorySlots::new(tools));
        of::<InventorySlots>(&inventory).bind(&player.inventory());
        root.add_child(&inventory);
        let sheet = Stylesheet::parse(self.bench.kit.elements.properties(), lss);
        assert_eq!(sheet.warnings(), []);
        let ui = UI::new(root, vec![sheet]);
        let holder = move |_: &Rc<dyn MenuPlayer>| ui.clone();
        ModularUIContainerMenu::new(1, &player, Rc::new(holder))
    }

    /// How many of anything there are, wherever.
    fn total(&self) -> i32 {
        let stacks = [self.items.stacks(), self.player.items.stacks()].concat();
        stacks.iter().flatten().map(|stack| stack.count).sum()
    }
}

// ---- shift-click ----

#[test]
fn a_stack_joins_the_same_before_it_takes_an_empty_slot() {
    let machine = Machine::new();
    let menu = machine.open(&[], "");
    machine.items.set_stack(2, stone(60));
    machine.items.set_stack(1, some("minecraft:dirt", 1));
    machine.player.items.set_stack(0, stone(10));
    // The rows come first in the tree, so the hotbar is behind them.
    let hotbar = PLAYER + 27;
    assert_eq!(menu.slots()[hotbar].index(), 0);
    assert!(menu.quick_move(hotbar));
    assert_eq!(
        machine.items.stacks(),
        [stone(6), some("minecraft:dirt", 1), stone(64), None]
    );
    assert_eq!(machine.player.items.stack(0), None);

    // Back again: to the first of the player's, though the stack came from the hotbar.
    assert!(menu.quick_move(2));
    assert_eq!(machine.player.items.stack(9), stone(64));
    assert_eq!((machine.items.stack(2), machine.total()), (None, 71));
}

#[test]
fn what_has_no_room_stays_where_it_was() {
    let machine = Machine::new();
    let menu = machine.open(&[], "");
    for slot in 0..4 {
        machine.items.set_stack(slot, stone(63));
    }
    machine.player.items.set_stack(9, stone(10));
    assert!(menu.quick_move(PLAYER));
    assert_eq!(machine.player.items.stack(9), stone(6));
    assert!(!menu.quick_move(PLAYER), "all are full");
    assert_eq!(machine.player.items.stack(9), stone(6));
    assert_eq!(machine.items.stacks(), vec![stone(64); 4]);
}

#[test]
fn a_higher_priority_comes_first_and_equals_stay_in_order() {
    let machine = Machine::new();
    let priority = ["", "quick-move-priority: 5", "", "quick-move-priority: -1"];
    let menu = machine.open(&priority, "");
    let mut order = Vec::new();
    for _ in 0..4 {
        let before = machine.items.stacks();
        machine.player.items.set_stack(9, stone(64));
        assert!(menu.quick_move(PLAYER));
        let after = machine.items.stacks();
        order.extend((0..4).filter(|slot| before[*slot] != after[*slot]));
    }
    assert_eq!(order, [1, 0, 2, 3]);

    // One that has some of it is before one with a higher priority that is empty.
    for slot in 0..4 {
        machine.items.set_stack(slot, None);
    }
    machine.items.set_stack(3, stone(1));
    machine.player.items.set_stack(9, stone(5));
    assert!(menu.quick_move(PLAYER));
    assert_eq!(machine.items.stacks(), [None, None, None, stone(6)]);
}

#[test]
fn a_stylesheet_says_who_may_be_reached() {
    let machine = Machine::new();
    let lss = "#machine_0 { accept-quick-move: false; } #machine_2 { quick-move-priority: 3; }";
    let menu = machine.open(&[], lss);
    machine.player.items.set_stack(9, stone(64));
    machine.player.items.set_stack(10, stone(64));
    assert!(menu.quick_move(PLAYER) && menu.quick_move(PLAYER + 1));
    assert_eq!(machine.items.stacks(), [None, stone(64), stone(64), None]);
    // One that takes nothing by shift-click still gives.
    machine.items.set_stack(0, stone(2));
    assert!(menu.quick_move(0));
    assert_eq!(machine.player.items.stack(9), stone(2));
}

#[test]
fn with_nowhere_to_go_nothing_moves() {
    let machine = Machine::new();
    let refuses = machine.open(&["accept-quick-move: false"; 4], "");
    let outputs = machine.open_with(&[], "", |slot| slot.with_can_place(|_| false));
    machine.player.items.set_stack(9, stone(3));
    let changes = Rc::new(Cell::new(0));
    for menu in [refuses, outputs] {
        let heard = Rc::clone(&changes);
        menu.slots()[PLAYER].on_change(move || heard.set(heard.get() + 1));
        assert!(!menu.quick_move(PLAYER));
        assert_eq!(menu.insert(ItemStack::of("a:b", 2), true), some("a:b", 2));
    }
    assert_eq!(machine.player.items.stack(9), stone(3));
    assert_eq!((machine.items.stacks(), changes.get()), (vec![None; 4], 0));
}

#[test]
fn a_slot_that_refuses_pickup_keeps_what_it_has() {
    let machine = Machine::new();
    let is_locked = Rc::new(Cell::new(true));
    let asked = Rc::clone(&is_locked);
    let menu = machine.open_with(&[], "", move |slot| {
        let asked = Rc::clone(&asked);
        slot.with_can_take(move |player| {
            assert_eq!(player.map(MenuPlayer::id), Some(TestPlayer::ID));
            !asked.get()
        })
    });
    machine.items.set_stack(0, stone(5));
    assert!(!menu.quick_move(0));
    assert_eq!(machine.items.stack(0), stone(5));
    is_locked.set(false);
    assert!(menu.quick_move(0));
    assert_eq!(machine.player.items.stack(9), stone(5));

    // Nor is there anything to do for an empty slot, and one that is not there.
    assert!(!menu.quick_move(0) && !menu.quick_move(1000));
}

#[test]
fn a_slot_said_to_be_the_player_s_is_on_their_side() {
    let machine = Machine::new();
    // A backpack, next to a machine.
    let menu = machine.open(&["is-player-slot: true", "is-player-slot: true"], "");
    machine.items.set_stack(0, stone(8));
    assert!(menu.quick_move(0));
    assert_eq!(machine.items.stacks(), [None, None, stone(8), None]);
    assert!(machine.player.items.stacks().iter().all(Option::is_none));
    assert!(menu.quick_move(2));
    assert_eq!(
        machine.items.stack(0),
        stone(8),
        "it is the first of their side"
    );
}

#[test]
fn the_player_s_inventory_is_theirs_whatever_the_style_says() {
    let machine = Machine::new();
    let menu = machine.open(&[], "#inventory_9 { is-player-slot: false !important; }");
    let slot = menu.item_slot(PLAYER).unwrap();
    slot.style().set(P::IS_PLAYER_SLOT, false);
    machine.player.items.set_stack(9, stone(8));
    assert!(menu.quick_move(PLAYER));
    assert_eq!(machine.items.stack(0), stone(8));
}

#[test]
fn nothing_is_lost_or_made_however_often_it_is_clicked() {
    let machine = Machine::new();
    let menu = machine.open(&["quick-move-priority: 2", "accept-quick-move: false"], "");
    for (slot, id) in ["a:a", "a:b", "a:c", "a:a", "a:b"].into_iter().enumerate() {
        machine
            .player
            .items
            .set_stack(7 * slot, some(id, 40 + 7 * slot as i32));
    }
    machine.items.set_stack(1, some("a:a", 33));
    let total = machine.total();
    let count = menu.slots().len();
    assert_eq!(count, PLAYER + 36);
    let mut moves = 0;
    for click in 0..400 {
        moves += usize::from(menu.quick_move(click * 17 % count));
        assert_eq!(machine.total(), total, "after {click}");
    }
    assert!(moves > 50, "{moves}");
}

#[test]
fn what_is_given_back_for_a_stack_is_kept() {
    let machine = Machine::new();
    let own = Rc::downgrade(&machine.player.items);
    let menu = machine.open(&[], "");
    // It gives one back for whatever is put in, into the very slot that came from.
    menu.slots()[0].on_change(move || {
        let own = own.upgrade().unwrap();
        assert_eq!(
            own.insert(9, ItemStack::of("minecraft:stone", 1), false),
            None
        );
    });
    machine.player.items.set_stack(9, stone(10));
    assert!(menu.quick_move(PLAYER));
    assert_eq!(machine.items.stack(0), stone(10));
    assert_eq!(machine.player.items.stack(9), stone(1));
}

#[test]
fn a_slot_that_is_there_twice_does_not_move_into_nothing() {
    let machine = Machine::new();
    let menu = machine.open(&["is-player-slot: true"; 4], "");
    let tools = &machine.bench.tools;
    let again = tools.element(ItemSlot::new(tools));
    of::<ItemSlot>(&again).bind(ItemHandlerSlot::new(machine.handler(), 0));
    menu.ui().root().add_child(&again);
    machine.items.set_stack(0, stone(10));
    menu.quick_move(0);
    assert_eq!(machine.items.stacks(), [stone(10), None, None, None]);
}

#[test]
fn a_client_waits_for_the_server() {
    let machine = Machine {
        player: TestPlayer::new(true),
        ..Machine::new()
    };
    let menu = machine.open(&[], "");
    machine.player.items.set_stack(9, stone(3));
    assert!(!menu.quick_move(PLAYER));
    assert_eq!(machine.player.items.stack(9), stone(3));
}

// ---- the menu ----

#[test]
fn a_new_slot_gets_the_next_number_and_an_old_one_keeps_its_own() {
    let machine = Machine::new();
    let menu = machine.open(&[], "");
    let tools = &machine.bench.tools;
    let first = menu.item_slot(0).unwrap();
    let count = menu.slots().len();

    let element = tools.element(ItemSlot::new(tools));
    assert!(menu.ui().root().add_child_at(&element, 0));
    assert_eq!(menu.slots().len(), count, "it only shows something");
    let slot = Rc::new(ItemHandlerSlot::new(machine.handler(), 3));
    of::<ItemSlot>(&element).bind(Rc::clone(&slot)).bind(slot);
    assert_eq!(menu.slots().len(), count + 1);
    assert_eq!(menu.item_slot(count), Some(element.clone()));
    assert_eq!(menu.item_slot(0), Some(first.clone()));
    // Bound to another, it has both numbers.
    for index in [2, 1] {
        of::<ItemSlot>(&element).bind(ItemHandlerSlot::new(machine.handler(), index));
    }
    let added: Vec<_> = menu.slots()[count..]
        .iter()
        .map(|slot| slot.index())
        .collect();
    assert_eq!(added, [3, 2, 1]);

    assert!(first.remove_self());
    assert_eq!(menu.slots().len(), count + 3);
    assert_eq!(menu.item_slot(0), Some(first.clone()));
    assert_eq!(menu.item_slot(count + 3), None);
    // It is let go with the UI, though something in it holds the manager.
    let (manager, gone) = (menu.sync_manager(), first.downgrade());
    drop((first, menu));
    assert!(manager.is_some() && gone.upgrade().is_none());
}

/// Stays open until it is told otherwise.
struct Lease {
    ui: UI,
    is_valid: Rc<Cell<bool>>,
}

impl ContainerUIHolder for Lease {
    fn create_ui(&self, _: &Rc<dyn MenuPlayer>) -> UI {
        self.ui.clone()
    }

    fn is_still_valid(&self, player: &dyn MenuPlayer) -> bool {
        player.id() == TestPlayer::ID && self.is_valid.get()
    }
}

#[test]
fn a_menu_ticks_and_ends_when_what_it_is_about_does() {
    let bench = Bench::new();
    let root = bench.kit.element("root", "width: 10; height: 10");
    let value = SyncValue::new("n", 0);
    root.add_sync_value(&value);
    let is_valid = Rc::new(Cell::new(true));
    let holder = Lease {
        ui: UI::new(root, Vec::new()),
        is_valid: Rc::clone(&is_valid),
    };
    let player = TestPlayer::of(&TestPlayer::new(false));
    let menu = ModularUIContainerMenu::new(3, &player, Rc::new(holder));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let wire = Rc::clone(&sent);
    let manager = menu.sync_manager().unwrap();
    manager.connect(move |packet: UiPacket| wire.borrow_mut().push(packet.id()));
    assert!(menu.tick_server());
    assert_eq!(*sent.borrow(), [""; 0]);
    value.set(4);
    is_valid.set(false);
    assert!(!menu.tick_server());
    assert_eq!(*sent.borrow(), [UiPacket::SYNC]);
    assert_eq!((menu.is_still_valid(), menu.ui().ticks()), (false, 2));
}

// ---- screens ----

#[test]
fn a_menu_is_shown_as_large_as_its_ui_with_its_slots_where_they_are() {
    let mut client = client();
    let machine = Machine {
        player: TestPlayer::new(true),
        ..Machine::new()
    };
    let menu = machine.open(&[], "");
    client.open_menu(&menu);
    client.open_menu(&menu);
    assert!(client.screen() == Some(menu.ui()) && menu.ui().root().ui().is_some());
    menu.ui().init(Size::of(300, 200));
    let root = menu.ui().root();
    assert_eq!(
        (root.position(), root.size()),
        ((60.0, 40.0).into(), (180.0, 120.0).into())
    );
    let slot = menu.item_slot(1).unwrap();
    let own = of::<ItemSlot>(&slot);
    assert_eq!(own.menu_position(), Some((1.0, 19.0).into()));

    assert_eq!(menu.hovered_slot(), None);
    menu.ui().mouse_moved(slot.position() + 5.0);
    assert_eq!(menu.hovered_slot(), Some(1));
    // The game has the press, and what it does to the slot is seen here.
    assert!(!menu.ui().mouse_pressed(slot.position() + 5.0, 0));
    menu.slots()[1].set(stone(2));
    assert_eq!(own.value(), stone(2));
    menu.ui()
        .mouse_moved(root.position() + Vec2::new(100.0, 10.0));
    assert_eq!(menu.hovered_slot(), None, "that is beside the slots");

    assert!(client.close_screen() && client.screen().is_none());
}

#[test]
fn a_screen_without_a_player_has_slots_and_nobody_to_tell() {
    let mut client = client();
    let tools = client.kit.clone();
    let items = Rc::new(ItemStackTransfer::of(vec![stone(1)]));
    let element = tools.element(ItemSlot::new(&tools));
    of::<ItemSlot>(&element).bind(ItemHandlerSlot::new(items, 0));
    let ui = client.open_screen(UI::new(element.clone(), Vec::new()), Instant::now());
    ui.init(Size::of(100, 100));
    let own = of::<ItemSlot>(&element);
    assert_eq!(own.value(), stone(1));
    assert!(own.slot().unwrap().may_pickup(None));
    assert!(!ui.sync_manager().is_connected() && !ui.sync_manager().tick());
    client.tick(Instant::now());
    assert_eq!(ui.ticks(), 1);
}
