use std::cell::Cell;

use serde_json::json;

use super::*;
use crate::gui::editor::WINDOW_ID;
use crate::gui::holder::fixture::TestPlayer;
use crate::gui::slot::ItemHandlerSlot;
use crate::gui::sync::{RpcEvent, SyncValue};
use crate::gui::ui::elements::fixture::{Bench, of};
use crate::gui::ui::elements::stacks::ItemSlot;
use crate::gui::ui::widget::{ModularUI, UIElement};
use crate::misc::ItemStackTransfer;
use crate::networking::UiPacket;
use crate::registry::RegistryError;

const POS: BlockPos = BlockPos::new(1, 2, 3);

fn furnace(is_lit: &str) -> BlockState {
    let mut state = BlockState::of("test:furnace");
    state.properties.insert("lit".to_owned(), is_lit.to_owned());
    state
}

/// The same menu types, and somebody, on each side.
struct Sides {
    types: [LDMenuTypes; 2],
    players: [Rc<TestPlayer>; 2],
}

impl Sides {
    /// `register` is called for the server, and then for the client.
    fn new(register: impl Fn(&Rc<Bench>, &mut LDMenuTypes)) -> Self {
        let bench = Rc::new(Bench::new());
        let types = [(); 2].map(|()| {
            let mut types = LDMenuTypes::new();
            register(&bench, &mut types);
            types
        });
        Self {
            types,
            players: [false, true].map(TestPlayer::new),
        }
    }

    fn server(&self) -> (&LDMenuTypes, Rc<dyn MenuPlayer>) {
        (&self.types[0], TestPlayer::of(&self.players[0]))
    }

    fn client(&self) -> (&LDMenuTypes, Rc<dyn MenuPlayer>) {
        (&self.types[1], TestPlayer::of(&self.players[1]))
    }

    /// Both menus, and what was sent for the second.
    #[track_caller]
    fn open(&self, provider: MenuProvider) -> ([ModularUIContainerMenu; 2], OpenMenu) {
        let (types, player) = self.server();
        let (server, packet) = types.open(&player, provider, 5).unwrap();
        let (types, player) = self.client();
        let (client, errors) = types.read(&player, &packet).unwrap();
        assert_eq!(errors, []);
        assert_eq!((server.container_id, client.container_id), (5, 5));
        assert!(!server.player().is_remote() && client.player().is_remote());
        ([server, client], packet)
    }
}

/// A root with that id, and a `value` in it that begins with `n` on the server and 0 on the client.
fn ui(bench: &Bench, id: &str, is_remote: bool, n: i32) -> (UI, SyncValue<i32>) {
    let root = bench.kit.element(id, "width: 100; height: 50");
    let value = SyncValue::new("value", if is_remote { 0 } else { n });
    root.add_sync_value(&value);
    (UI::new(root, Vec::new()), value)
}

fn id(menu: &ModularUIContainerMenu) -> String {
    menu.ui().root().id().to_string()
}

// ---- blocks ----

#[test]
fn a_block_has_a_ui_on_both_sides_as_long_as_it_is_there() {
    type Seen = Rc<RefCell<Vec<(BlockPos, BlockState, i32)>>>;
    let seen = Seen::default();
    let log = Rc::clone(&seen);
    let sides = Sides::new(move |bench, types| {
        let (bench, log) = (Rc::clone(bench), Rc::clone(&log));
        let make = move |holder: &BlockUIHolder| {
            let (ui, value) = ui(&bench, "furnace", holder.player.is_remote(), 9);
            let (log, pos, state) = (Rc::clone(&log), holder.pos, holder.block_state.clone());
            value.on_receive(move |n| log.borrow_mut().push((pos, state.clone(), *n)));
            ui
        };
        let register = LDLRegister::new("test:furnace");
        types.blocks.register(register, Rc::new(make)).unwrap();
    });
    let (types, player) = sides.server();
    assert!(types.block_ui(&player, POS).is_none(), "nothing is loaded");
    let block = &sides.players[0].block;
    block.replace(Some(BlockState::of("minecraft:stone")));
    assert!(types.block_ui(&player, POS).is_none(), "that has no UI");
    block.replace(Some(furnace("false")));

    let ([server, client], packet) = sides.open(types.block_ui(&player, POS).unwrap());
    assert_eq!(
        (id(&server), id(&client)),
        ("furnace".into(), "furnace".into())
    );
    assert_eq!(
        (&*packet.menu_type, &*packet.title),
        (BLOCK_UI, "block.test.furnace")
    );
    // The client has not seen the block, and knows it from the packet.
    assert_eq!(*seen.borrow(), [(POS, furnace("false"), 9)]);

    assert!(server.tick_server());
    block.replace(Some(furnace("true")));
    assert!(server.tick_server(), "it is the same block");
    block.replace(Some(BlockState::default()));
    assert!(!server.tick_server());
}

#[test]
fn a_block_can_say_itself_what_it_is_called_and_how_long_it_is_open() {
    struct Door(Bench);
    impl BlockUI for Door {
        fn create_ui(&self, _: &BlockUIHolder) -> UI {
            ui(&self.0, "door", true, 0).0
        }

        fn is_still_valid(&self, holder: &BlockUIHolder) -> bool {
            holder.player.id() == TestPlayer::ID
        }

        fn title(&self, _: &BlockUIHolder) -> String {
            "test.door".to_owned()
        }
    }
    let mut types = LDMenuTypes::default();
    let door = Rc::new(Door(Bench::new()));
    types
        .blocks
        .register(LDLRegister::new("test:door"), door)
        .unwrap();
    let own = TestPlayer::new(false);
    own.block.replace(Some(BlockState::of("test:door")));
    let player = TestPlayer::of(&own);
    let provider = types.block_ui(&player, POS).unwrap();
    assert_eq!(provider.title, "test.door");
    own.block.replace(None);
    assert!(provider.holder.is_still_valid(&*player));
}

// ---- items ----

#[test]
fn an_item_has_a_ui_until_something_else_is_in_the_hand() {
    let holders = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&holders);
    let sides = Sides::new(move |bench, types| {
        let (bench, log) = (Rc::clone(bench), Rc::clone(&log));
        let make = move |holder: &HeldItemUIHolder| {
            log.borrow_mut().push(holder.clone());
            ui(&bench, "wand", holder.player.is_remote(), 1).0
        };
        types
            .items
            .register(LDLRegister::new("test:tools/wand"), Rc::new(make))
            .unwrap();
    });
    let (types, player) = sides.server();
    let own = &sides.players[0];
    assert!(
        types.held_item_ui(&player, Hand::OffHand).is_none(),
        "it is empty"
    );
    let mut wand = ItemStack::of("test:tools/wand", 1);
    wand.components.insert("test:mode".to_owned(), json!(1));
    *own.hands.borrow_mut() = [
        Some(ItemStack::of("minecraft:stone", 1)),
        Some(wand.clone()),
    ];
    assert!(
        types.held_item_ui(&player, Hand::MainHand).is_none(),
        "that has no UI"
    );

    let provider = types.held_item_ui(&player, Hand::OffHand).unwrap();
    assert_eq!(provider.title, "item.test.tools.wand");
    let ([server, _client], _) = sides.open(provider);
    let [holder, remote] = &holders.borrow()[..] else {
        panic!("one for each side");
    };
    assert_eq!((remote.stack(), remote.hand), (wand.clone(), Hand::OffHand));

    // What the UI does to the item leaves it the same item.
    let mut other = wand.clone();
    other.components.insert("test:mode".to_owned(), json!(2));
    own.is_alive.set(false);
    assert!(!holder.set_stack(other.clone()));
    assert_eq!(
        (holder.stack(), server.is_still_valid()),
        (wand.clone(), true)
    );
    own.is_alive.set(true);
    assert!(holder.set_stack(other.clone()) && server.is_still_valid());
    assert_eq!(player.held_item(Hand::OffHand), Some(other.clone()));

    // One that looks alike is another, and is not written over.
    own.hands.borrow_mut()[1] = Some(wand.clone());
    assert!(!server.is_still_valid() && !holder.set_stack(other.clone()));
    assert_eq!(player.held_item(Hand::OffHand), Some(wand));
    own.hands.borrow_mut()[1] = None;
    assert!(!server.tick_server());
    own.hands.borrow_mut()[1] = Some(other.clone());
    assert!(server.is_still_valid());
    let used_up = ItemStack::of("test:tools/wand", 0);
    assert!(holder.set_stack(used_up) && !server.is_still_valid());
    assert_eq!(player.held_item(Hand::OffHand), None);
}

// ---- names ----

#[test]
fn a_player_s_ui_is_found_by_its_name_and_is_theirs_alone() {
    let opened = Rc::new(Cell::new(0));
    let count = Rc::clone(&opened);
    let sides = Sides::new(move |bench, types| {
        let (bench, count) = (Rc::clone(bench), Rc::clone(&count));
        let make: PlayerUI = Rc::new(move |player| {
            count.set(count.get() + 1);
            // What there is one of for each menu.
            let (bench, n) = (Rc::clone(&bench), count.get());
            let is_known = player.id() == TestPlayer::ID;
            let holder = move |player: &Rc<dyn MenuPlayer>| {
                ui(&bench, &format!("menu {n}"), player.is_remote(), n).0
            };
            is_known.then(|| Rc::new(holder) as _)
        });
        let register = || LDLRegister::new("test:a/b");
        types
            .players
            .register(register(), Rc::clone(&make))
            .unwrap();
        let taken = RegistryError::Taken(PLAYER_UI.to_owned(), "test:a/b".to_owned());
        assert_eq!(types.players.register(register(), make), Err(taken));
        types
            .players
            .register(LDLRegister::new("test:none"), Rc::new(|_| None))
            .unwrap();
    });
    let (types, player) = sides.server();
    for unknown in ["test:gone", "test:none", ""] {
        assert!(types.player_ui(&player, unknown).is_none(), "{unknown}");
    }
    let ([server, client], packet) = sides.open(types.player_ui(&player, "test:a/b").unwrap());
    assert_eq!(
        (id(&server), id(&client)),
        ("menu 1".into(), "menu 2".into())
    );
    assert_eq!(
        (&*packet.menu_type, &*packet.title),
        (PLAYER_UI, "test.a/b")
    );
    sides.players[0].block.replace(None);
    assert!(server.tick_server(), "it is about nothing that can go");
}

/// What `LDMenuTypes.init` does for the UI editor, as a host does it.
#[test]
fn the_editor_is_only_on_the_client_and_the_server_knows_that_it_is_open() {
    let sides = Sides::new(|bench, types| {
        let bench = Rc::clone(bench);
        let make: PlayerUI = Rc::new(move |_| {
            let bench = Rc::clone(&bench);
            let holder = move |player: &Rc<dyn MenuPlayer>| {
                let id = if player.is_remote() { "editor" } else { "" };
                UI::new(bench.kit.element(id, ""), Vec::new())
            };
            Some(Rc::new(holder))
        });
        types
            .players
            .register(LDLRegister::new(WINDOW_ID), make)
            .unwrap();
    });
    let (types, player) = sides.server();
    let ([server, client], packet) = sides.open(types.player_ui(&player, WINDOW_ID).unwrap());
    assert_eq!((id(&server), id(&client)), (String::new(), "editor".into()));
    assert_eq!(packet.title, "ldlib2.ui_editor");
}

// ---- menu types ----

#[test]
fn a_mod_adds_a_menu_type_once_and_none_when_all_are_there() {
    let mut types = LDMenuTypes::new();
    assert_eq!(
        types.types.names().collect::<Vec<_>>(),
        [BLOCK_UI, HELD_ITEM_UI, PLAYER_UI]
    );
    let none = || MenuType::new(|_, _, _| None);
    let taken = RegistryError::Taken("minecraft:menu".to_owned(), BLOCK_UI.to_owned());
    let twice = types.types.register(LDLRegister::new(BLOCK_UI), none());
    assert_eq!(twice, Err(taken));

    let bench = Bench::new();
    let own = MenuType::new(move |_, _, data| {
        let id = data.as_str()?.to_owned();
        let root = bench.kit.element(&id, "");
        let ui = UI::new(root, Vec::new());
        Some(Rc::new(move |_: &Rc<dyn MenuPlayer>| ui.clone()))
    });
    types
        .types
        .register(LDLRegister::new("test:own"), own)
        .unwrap();
    types.types.set_frozen(true);
    let frozen = types.types.register(LDLRegister::new("test:late"), none());
    assert_eq!(
        frozen,
        Err(RegistryError::Frozen("minecraft:menu".to_owned()))
    );

    let player = TestPlayer::of(&TestPlayer::new(true));
    let packet = |menu_type: &str, data: Value| {
        let mut writer = Writer::new();
        writer.write_value(&data);
        writer.write_var_int(0);
        OpenMenu {
            container_id: 1,
            menu_type: menu_type.to_owned(),
            title: String::new(),
            data: writer.into_bytes(),
        }
    };
    let read = |packet: &OpenMenu| types.read(&player, packet).map(|(menu, _)| id(&menu));
    assert_eq!(
        read(&packet("test:own", json!("mine"))),
        Ok("mine".to_owned())
    );
    let no_ui = |menu: &str| Err(MenuError::NoUI(menu.to_owned()));
    assert_eq!(read(&packet("test:own", json!(1))), no_ui("test:own"));
    // Whatever the other side says of a block, an item or a name nobody here has registered.
    let state = json!({ "Name": "test:gone" });
    assert_eq!(
        read(&packet(BLOCK_UI, json!([[1, 2, 3], state]))),
        no_ui(BLOCK_UI)
    );
    assert_eq!(read(&packet(BLOCK_UI, json!("test:gone"))), no_ui(BLOCK_UI));
    let item = json!(["MAIN_HAND", { "id": "test:gone" }]);
    assert_eq!(read(&packet(HELD_ITEM_UI, item)), no_ui(HELD_ITEM_UI));
    assert_eq!(
        read(&packet(PLAYER_UI, json!("test:gone"))),
        no_ui(PLAYER_UI)
    );
    let late = MenuError::UnknownType("test:late".to_owned());
    assert_eq!(late.to_string(), "no menu type \"test:late\"");
    assert_eq!(read(&packet("test:late", json!(null))), Err(late.clone()));

    // A server does not open what no client can read.
    let provider = MenuProvider {
        menu_type: "test:late".to_owned(),
        title: String::new(),
        data: Value::Null,
        holder: Rc::new(|_: &Rc<dyn MenuPlayer>| panic!("it is not made")),
    };
    assert_eq!(types.open(&player, provider, 1).err(), Some(late));
}

#[test]
fn a_packet_that_was_cut_short_is_noticed_wherever_that_is() {
    let sides = Sides::new(|bench, types| {
        let bench = Rc::clone(bench);
        let make = move |holder: &BlockUIHolder| ui(&bench, "", holder.player.is_remote(), 7).0;
        let register = LDLRegister::new("test:furnace");
        types.blocks.register(register, Rc::new(make)).unwrap();
    });
    sides.players[0].block.replace(Some(furnace("true")));
    let (types, player) = sides.server();
    let (_, whole) = types
        .open(&player, types.block_ui(&player, POS).unwrap(), 1)
        .unwrap();
    let (types, player) = sides.client();
    let read = |data: Vec<u8>| {
        types.read(
            &player,
            &OpenMenu {
                data,
                ..whole.clone()
            },
        )
    };
    let (mut without_menu, mut without_values) = (0, 0);
    for length in 0..whole.data.len() {
        match read(whole.data[..length].to_vec()) {
            Err(error) => {
                assert_eq!(error, MenuError::Malformed(BLOCK_UI.to_owned()));
                without_menu += 1;
            }
            Ok((_, errors)) => {
                assert_eq!(errors, [SyncError::Malformed], "{length}");
                without_values += 1;
            }
        }
    }
    assert!(without_menu > 0 && without_values > 0);
    let long = [&whole.data[..], &[0]].concat();
    assert_eq!(read(long).unwrap().1, [SyncError::Malformed]);
    assert_eq!(read(whole.data.clone()).unwrap().1, []);
}

// ---- both sides ----

#[test]
fn whoever_listens_may_add_to_a_menu_before_its_values_are_sent() {
    let sides = Sides::new(|bench, types| {
        let own = Rc::clone(bench);
        let make: PlayerUI = Rc::new(move |_| {
            let bench = Rc::clone(&own);
            Some(Rc::new(move |player: &Rc<dyn MenuPlayer>| {
                ui(&bench, "root", player.is_remote(), 3).0
            }))
        });
        types
            .players
            .register(LDLRegister::new("test:ui"), make)
            .unwrap();
        let bench = Rc::clone(bench);
        types.on_create(move |menu| {
            let (added, _) = ui(&bench, "added", menu.player().is_remote(), 8);
            menu.ui().root().add_child(&added.root);
        });
    });
    let (types, player) = sides.server();
    let ([_, client], _) = sides.open(types.player_ui(&player, "test:ui").unwrap());
    let mut writer = Writer::new();
    client.write_initial_data(&mut writer);
    // What the client has now is what the server had: 3 and 8.
    let mut reader = Reader::new(writer.as_bytes());
    let count = reader.read_var_int();
    let mut entry = || {
        reader.read_var_int();
        let name = reader.read_str();
        let bytes = reader.read_bytes();
        (name, Reader::new(&bytes).read_value())
    };
    let values: Vec<_> = (0..count).map(|_| entry()).collect();
    let value = |n: i32| ("value".to_owned(), json!(n));
    assert_eq!(values, [value(3), value(8)]);
}

/// Has each side send to the other, and keeps what is under way.
fn connect(ui: &ModularUI) -> Rc<RefCell<Vec<UiPacket>>> {
    let wire = Rc::new(RefCell::new(Vec::new()));
    let sent = Rc::clone(&wire);
    ui.sync_manager()
        .connect(move |packet| sent.borrow_mut().push(packet));
    wire
}

#[test]
fn a_slot_that_is_added_later_has_the_same_number_on_both_sides() {
    let chests = [(); 2].map(|()| Rc::new(ItemStackTransfer::new(3)));
    let made = Rc::new(RefCell::new(Vec::new()));
    let (own, log) = (chests.clone(), Rc::clone(&made));
    let sides = Sides::new(move |bench, types| {
        let (bench, own, log) = (Rc::clone(bench), own.clone(), Rc::clone(&log));
        let make: PlayerUI = Rc::new(move |player| {
            let chest = Rc::clone(&own[usize::from(player.is_remote())]);
            let (bench, log) = (Rc::clone(&bench), Rc::clone(&log));
            Some(Rc::new(move |_: &Rc<dyn MenuPlayer>| {
                let root = bench.kit.element("root", "width: 100; height: 50");
                let (tools, chest, weak) =
                    (bench.tools.clone(), Rc::clone(&chest), root.downgrade());
                let add = move |index: usize| {
                    let element: UIElement = tools.element(ItemSlot::new(&tools));
                    let chest = Rc::<ItemStackTransfer>::clone(&chest);
                    of::<ItemSlot>(&element).bind(ItemHandlerSlot::new(chest, index));
                    // In front, so that the order of the tree is not the one they came in.
                    weak.upgrade().unwrap().add_child_at(&element, 0);
                };
                add(0);
                let show =
                    RpcEvent::new(move |indices: Vec<usize>| indices.into_iter().for_each(&add));
                log.borrow_mut().push(root.add_rpc_event(&show));
                UI::new(root, Vec::new())
            }))
        });
        types
            .players
            .register(LDLRegister::new("test:chest"), make)
            .unwrap();
    });
    let (types, player) = sides.server();
    let ([server, client], _) = sides.open(types.player_ui(&player, "test:chest").unwrap());
    let (down, up) = (connect(server.ui()), connect(client.ui()));
    let numbers = |menu: &ModularUIContainerMenu| -> Vec<usize> {
        menu.slots().iter().map(|slot| slot.index()).collect()
    };
    // The server adds one in each tick, and the client is told of both at once.
    let made = made.borrow();
    for index in [1, 2] {
        assert!(made[1].send(vec![index]) && server.tick_server());
        for packet in up.take() {
            assert_eq!(packet.execute(&server), []);
        }
    }
    assert!(made[0].send(vec![1, 2]));
    for packet in down.take() {
        assert_eq!(packet.execute(&client), []);
    }
    assert_eq!(numbers(&server), [0, 1, 2]);
    assert_eq!(numbers(&client), [0, 1, 2]);

    // So the game can say what is in one by its number.
    chests[0].replace(2, Some(ItemStack::of("a:b", 4)), false);
    client.slots()[2].set(server.slots()[2].stack());
    assert_eq!(chests[1].stacks(), chests[0].stacks());
}
