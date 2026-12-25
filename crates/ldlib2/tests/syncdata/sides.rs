//! The scenarios of `test/uitest/mp/`: `MPSyncSmokeScenario`, `MPBlockEntitySyncScenario`,
//! `MPBlockEntityBatchSyncScenario` and `MPBlockEntityUnwatchedSyncScenario`.
//!
//! In Java these are a server and two clients, a process each. Here they are the [`World`] of the first and
//! two of the other kind, a [`Port`] between them, and everything goes over that as bytes. What a chunk does
//! when somebody comes to see it, or leaves, is the world's: it sends the first sync, or says that the
//! chunk is gone.
//!
//! The players are where the scenario puts them, and see the chunks it says they do.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Value, json};
use uuid::Uuid;

use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::widget::EventKind;
use ldlib2::syncdata::{
    BlockEntityHolder, ChunkPos, FieldHolder, ManagedStorage, Reader, RpcManagedHolder, RpcMethod,
    RpcMethodMeta, RpcSender, SyncHolder, SyncPacketBatch, SyncUpdate, Writer,
};
use ldlib2::uitest::{Failure, Port, RunConfig, Scenario, TestContext, run};
use ldlib2::utils::data::BlockPos;

use crate::machine::{self, Bench, BenchState, Placed, State};
use crate::probe::{Shared, key, stack};

/// How long a message takes, in ticks.
const LATENCY: u64 = 2;

fn name_of(player: usize) -> Uuid {
    Uuid::from_u128(player as u128 + 1)
}

/// Who a player is, among those of the scenarios.
const A: usize = 0;
const B: usize = 1;

/// One client: its end of the wire, and the blocks it has.
struct Client<S> {
    wire: Port,
    blocks: RefCell<HashMap<BlockPos, BlockEntityHolder<S>>>,
}

/// The server's end of a client.
struct Player {
    wire: Port,
    sees: RefCell<HashSet<ChunkPos>>,
}

/// A server with blocks of one type in it, and two clients.
struct World<S> {
    make: fn(BlockPos) -> Placed<S>,
    blocks: RefCell<BTreeMap<[i32; 3], Placed<S>>>,
    players: [Player; 2],
    clients: [Client<S>; 2],
    batch: RefCell<SyncPacketBatch<BlockPos>>,
}

fn write(update: &SyncUpdate) -> Vec<u8> {
    let mut writer = Writer::new();
    update.write(&mut writer);
    writer.into_bytes()
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::from_value(value.clone()).unwrap()
}

impl<S: 'static> World<S> {
    /// It is awake for as long as the scenario is.
    fn open(t: &mut TestContext, make: fn(BlockPos) -> Placed<S>) -> Result<Rc<Self>, Failure> {
        let wires = [(); 2].map(|()| t.wire(LATENCY));
        let [(to_a, a), (to_b, b)] = wires;
        let player = |wire| Player {
            wire,
            sees: RefCell::default(),
        };
        let client = |wire| Client {
            wire,
            blocks: RefCell::default(),
        };
        let world = Rc::new(Self {
            make,
            blocks: RefCell::default(),
            players: [player(to_a), player(to_b)],
            clients: [client(a), client(b)],
            batch: RefCell::default(),
        });
        let ui = t.stage.load("<ui><root/></ui>")?;
        let ticking = Rc::clone(&world);
        ui.root.on(EventKind::Tick, move |_| ticking.tick());
        t.as_role("world", |t| t.open("the world", ui))?;
        Ok(world)
    }

    fn tick(&self) {
        for (i, player) in self.players.iter().enumerate() {
            while let Some(call) = player.wire.receive() {
                let pos: BlockPos = serde_json::from_value(call["at"].clone()).unwrap();
                let sender = RpcSender::Client { player: name_of(i) };
                self.on_server(pos, |block| {
                    let handled = block.handle_rpc_packet(&sender, &bytes(&call["rpc"]));
                    assert_eq!(handled, Ok(()));
                });
            }
        }
        let mut batch = self.batch.borrow_mut();
        for (block, _) in self.blocks.borrow().values() {
            batch.sync(block, block.pos(), block.tracking_pos(), false);
        }
        let watch = |chunk| {
            self.players
                .iter()
                .filter(move |p| p.sees.borrow().contains(&chunk))
        };
        batch.send(
            |chunk| watch(chunk).next().is_some(),
            |chunk, packets| {
                for packet in packets {
                    let updates = packet
                        .iter()
                        .map(|(pos, update)| json!([pos, write(update)]));
                    let updates: Value = updates.collect();
                    watch(chunk).for_each(|p| p.wire.send(json!({ "updates": updates })));
                }
            },
        );
        for client in &self.clients {
            while let Some(message) = client.wire.receive() {
                self.receive(client, &message);
            }
        }
    }

    fn receive(&self, client: &Client<S>, message: &Value) {
        let mut blocks = client.blocks.borrow_mut();
        let at = |value: &Value| serde_json::from_value::<BlockPos>(value.clone()).unwrap();
        if let Some(chunk) = message.get("gone") {
            blocks.retain(|_, block| json!(block.tracking_pos()) != *chunk);
        }
        for entry in message["blocks"].as_array().into_iter().flatten() {
            let pos = at(&entry[0]);
            let (block, _) = (self.make)(pos);
            assert!(block.deserialize_initial_data(entry[1].as_object().unwrap()));
            blocks.insert(pos, block);
        }
        for entry in message["updates"].as_array().into_iter().flatten() {
            let update = bytes(&entry[1]);
            let update = SyncUpdate::read(&mut Reader::new(&update)).unwrap();
            // As in Java, an update of a block that is not there is nobody's.
            if let Some(block) = blocks.get(&at(&entry[0])) {
                assert!(block.handle_sync_packet(&update));
            }
        }
        if let Some(call) = message.get("rpc") {
            let block = &blocks[&at(&message["at"])];
            let handled = block.handle_rpc_packet(&RpcSender::Server, &bytes(call));
            assert_eq!(handled, Ok(()));
        }
        if let Some(pos) = message.get("removed") {
            blocks.remove(&at(pos));
        }
    }

    /// `setBlockAndUpdate`.
    fn place(&self, pos: BlockPos, change: impl FnOnce(&mut S)) {
        let made = (self.make)(pos);
        change(&mut made.0.state().borrow_mut());
        self.blocks.borrow_mut().insert(pos.to_array(), made);
    }

    fn remove(&self, pos: BlockPos) {
        self.blocks.borrow_mut().remove(&pos.to_array());
        let players = self.players.iter();
        players.for_each(|p| p.wire.send(json!({ "removed": pos })));
    }

    /// `moveTo` — somewhere from where the player sees these chunks and no others.
    fn sees(&self, player: usize, chunks: &[ChunkPos]) {
        let player = &self.players[player];
        let now: HashSet<_> = chunks.iter().copied().collect();
        let before = player.sees.replace(now.clone());
        for gone in before.difference(&now) {
            player.wire.send(json!({ "gone": gone }));
        }
        for new in now.difference(&before) {
            let blocks = self.blocks.borrow();
            let there = blocks.values().filter(|(b, _)| b.tracking_pos() == *new);
            let there = there.map(|(b, _)| json!([b.pos(), b.serialize_initial_data()]));
            let there: Value = there.collect();
            player.wire.send(json!({ "blocks": there }));
        }
    }

    fn both_see(&self, chunks: &[ChunkPos]) {
        self.sees(A, chunks);
        self.sees(B, chunks);
    }

    fn on_server<T>(&self, pos: BlockPos, read: impl FnOnce(&BlockEntityHolder<S>) -> T) -> T {
        read(&self.blocks.borrow()[&pos.to_array()].0)
    }

    fn change(&self, pos: BlockPos, change: impl FnOnce(&mut S)) {
        self.on_server(pos, |block| change(&mut block.state().borrow_mut()));
    }

    /// What a client has at a position, if it has anything there.
    fn on_client<T>(&self, client: usize, pos: BlockPos, read: impl FnOnce(&S) -> T) -> Option<T> {
        let blocks = self.clients[client].blocks.borrow();
        blocks.get(&pos).map(|block| read(&block.state().borrow()))
    }

    /// `rpcToPlayer`.
    fn call(&self, player: usize, pos: BlockPos, name: &str, args: &[Value]) {
        let call = self.on_server(pos, |block| block.encode_rpc(0, name, args));
        let wire = &self.players[player].wire;
        wire.send(json!({ "at": pos, "rpc": call.unwrap() }));
    }

    /// `rpcToServer`.
    fn call_server(&self, client: usize, pos: BlockPos, name: &str, args: &[Value]) {
        let client = &self.clients[client];
        let call = client.blocks.borrow()[&pos].encode_rpc(0, name, args);
        client.wire.send(json!({ "at": pos, "rpc": call.unwrap() }));
    }

    /// `setUnsaved(false)`, and whether it is unsaved again.
    fn saves(&self, pos: BlockPos) -> Rc<Cell<u32>> {
        Rc::clone(&self.blocks.borrow()[&pos.to_array()].1)
    }
}

/// `syncAll` and `sync` — until these clients have at `pos` what the server has.
fn wait_for<S: 'static, T: PartialEq + std::fmt::Debug>(
    t: &mut TestContext,
    world: &World<S>,
    clients: &[usize],
    pos: BlockPos,
    of: fn(&S) -> T,
) -> Result<(), Failure> {
    for client in clients {
        t.wait_for_sync(
            &format!("client {client} at {pos}"),
            |_| Some(world.on_server(pos, |block| of(&block.state().borrow()))),
            |_| world.on_client(*client, pos, of),
        )?;
    }
    Ok(())
}

#[track_caller]
fn pass(name: &str, body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) {
    let report = run(&RunConfig::default(), &[Scenario::new(name, "mp", body)]);
    assert!(report.is_pass(), "{}", report.summary());
}

/// `MPBlockEntitySyncScenario`, the fields. A label that comes through the stream codec is in capitals in
/// Java, and here there is no such codec: see [`crate::shapes`].
#[test]
fn every_field_of_a_block_reaches_both_clients() {
    pass("block_entity_sync", |t| {
        let pos = BlockPos::new(4, -60, 2);
        let both = [A, B];
        let world = World::open(t, machine::machine)?;
        world.place(pos, |state| *state = machine::seeded());
        world.both_see(&[(0, 0)]);
        wait_for(t, &world, &both, pos, State::synced)?;
        for client in both {
            let state = world.on_client(client, pos, State::clone).unwrap();
            t.check_equals("held back or not, the first sync has it", 5, state.gated);
            t.check_equals("and what is lazy", 7, state.lazy_value);
            t.check_equals("what is only saved is not synced", 0, state.server_only);
        }

        world.change(pos, |state| {
            state.anchor = BlockPos::new(-4, 5, -6);
            state.label = "alex".into();
            state.codec_tags.push("b".into());
            state.maybe_anchor = Some(BlockPos::new(7, 8, 9));
            state.counter = 2;
            state.stack.as_mut().unwrap().count += 1;
            state.positions.push(pos + BlockPos::Y);
            state.scores.insert("b".into(), 2);
            state.gated = 0;
            state.lazy_value = 8;
        });
        wait_for(t, &world, &both, pos, State::synced)?;
        t.wait_ticks(10)?;
        for client in both {
            let state = world.on_client(client, pos, State::clone).unwrap();
            t.check_equals("the condition held it back", 5, state.gated);
            t.check_equals("nobody marked it", 7, state.lazy_value);
            // The seeds themselves were a change too, and may have been sent after the first sync.
            t.check_equals("the listener", Some(&(1, 2)), state.counter_changes.last());
        }

        world.change(pos, |state| state.gated = 6);
        world.on_server(pos, |block| block.storage().mark_dirty("lazy_value"));
        wait_for(t, &world, &both, pos, |state| {
            (state.gated, state.lazy_value)
        })
    });
}

/// `MPBlockEntitySyncScenario`, the calls. To whom one is sent is up to the host, so that A does not have what
/// was only for B says nothing here.
#[test]
fn a_call_goes_to_whom_it_is_for() {
    pass("block_entity_rpc", |t| {
        let pos = BlockPos::new(4, -60, 2);
        let world = World::open(t, machine::machine)?;
        world.place(pos, |_| ());
        world.both_see(&[(0, 0)]);
        wait_for(t, &world, &[A, B], pos, State::synced)?;
        let last_on = |client| world.on_client(client, pos, |state| state.last_rpc.clone());
        let ping = |message: &str| [json!(message)];

        world.call_server(A, pos, "rpc_ping", &ping("hello from A"));
        let expected = format!("{}:hello from A", name_of(A));
        t.wait_until("the server has A's call", |_| {
            world.on_server(pos, |block| block.state().borrow().last_rpc == expected)
        })?;

        for client in [A, B] {
            world.call(client, pos, "rpc_ping", &ping("to everyone"));
        }
        for client in [A, B] {
            t.wait_until("it is there", |_| {
                last_on(client).as_deref() == Some("server:to everyone")
            })?;
        }
        world.call(B, pos, "rpc_ping", &ping("only to B"));
        t.wait_until("B has it", |_| {
            last_on(B).as_deref() == Some("server:only to B")
        })
    });
}

/// `MPBlockEntitySyncScenario`, the client that leaves and comes back.
#[test]
fn who_comes_back_has_what_changed_meanwhile() {
    pass("block_entity_reload", |t| {
        let pos = BlockPos::new(4, -60, 2);
        let world = World::open(t, machine::machine)?;
        world.place(pos, |state| *state = machine::seeded());
        world.both_see(&[(0, 0)]);
        wait_for(t, &world, &[A, B], pos, State::synced)?;

        world.sees(B, &[(63, 62)]);
        t.wait_until("the block is gone", |_| {
            world.on_client(B, pos, |_| ()).is_none()
        })?;
        world.change(pos, |state| {
            *state = State {
                label: "bob".into(),
                counter: 3,
                anchor: state.anchor,
                gated: 6,
                lazy_value: 8,
                ..State::default()
            }
        });
        wait_for(t, &world, &[A], pos, State::synced)?;
        t.check(
            "B still has none",
            world.on_client(B, pos, |_| ()).is_none(),
        );

        world.sees(B, &[(0, 0)]);
        wait_for(t, &world, &[B], pos, State::synced)?;
        let held_back = world.on_client(B, pos, |state| (state.gated, state.lazy_value));
        t.check_equals("with what is held back", Some((6, 8)), held_back);
        let on_a = world.on_client(A, pos, |state| state.lazy_value);
        t.check_equals("which A was not told", Some(7), on_a);
        Ok(())
    });
}

/// `MPBlockEntityBatchSyncScenario`. That the block which was removed is gone from the clients is the world's
/// doing, and not checked.
#[test]
fn blocks_that_change_in_one_tick_all_arrive() {
    pass("block_entity_batch", |t| {
        // Three in chunk (0, 0), one in chunk (1, 0).
        let positions = [8, 9, 10, 24].map(|x| BlockPos::new(x, -60, 8));
        let both = [A, B];
        let world = World::open(t, machine::machine)?;
        for (i, pos) in positions.into_iter().enumerate() {
            world.place(pos, |state| {
                state.counter = i as i32 + 1;
                state.label = format!("first{i}");
            });
        }
        world.both_see(&[(0, 0), (1, 0)]);
        for pos in positions {
            wait_for(t, &world, &both, pos, State::synced)?;
        }

        for (i, pos) in positions.into_iter().enumerate() {
            world.change(pos, |state| {
                state.counter += 10;
                state.label = format!("second{i}");
                state.stack = Some(stack("diamond", i as i32 + 1));
                state.positions.push(pos);
                state.scores.insert("i".into(), i as i32);
            });
        }
        for pos in positions {
            wait_for(t, &world, &both, pos, State::synced)?;
        }
        t.check_equals(
            "the last of them",
            Some(14),
            world.on_client(B, positions[3], |state| state.counter),
        );

        world.remove(positions[1]);
        world.change(positions[0], |state| state.counter = 100);
        world.change(positions[2], |state| state.label = "third".into());
        world.change(positions[3], |state| {
            state.stack.as_mut().unwrap().count += 5
        });
        for pos in [positions[0], positions[2], positions[3]] {
            wait_for(t, &world, &both, pos, State::synced)?;
        }
        Ok(())
    });
}

/// `describe` of `MPBlockEntityUnwatchedSyncScenario`.
fn described(state: &BenchState) -> Value {
    let logic = state.logic.state.borrow();
    json!({
        "tier": state.tier, "energy": state.energy, "progress": logic.progress,
        "working": logic.working, "input": state.import_items.slots[0],
        "output": state.export_items.slots[0], "tank": state.tank.fluid,
    })
}

/// `MPBlockEntityUnwatchedSyncScenario`, its `SyncTestBlockEntity`.
#[test]
fn who_comes_gets_every_kind_of_field_that_changed_unwatched() {
    pass("block_entity_unwatched_fields", |t| {
        let pos = BlockPos::new(40, -60, 40);
        let near = [(2, 2)];
        let world = World::open(t, machine::machine)?;
        world.place(pos, |state| {
            state.counter = 1;
            state.label = "start".into();
        });
        world.both_see(&near);
        wait_for(t, &world, &[A, B], pos, State::synced)?;
        world.both_see(&[]);
        world.change(pos, |state| state.counter = 2);
        t.wait_ticks(10)?;

        world.change(pos, |state| {
            state.label = "away".into();
            state.counter = 3;
            state.stack = Some(stack("diamond", 2));
            state.positions.push(pos);
            state.scores.insert("away".into(), 1);
        });
        t.wait_ticks(10)?;
        let waits = |block: &machine::Block| block.storage().has_dirty_sync_fields();
        t.check("they wait", world.on_server(pos, waits));
        world.change(pos, |state| {
            state.label = "still away".into();
            state.stack.as_mut().unwrap().count += 3;
            state.scores.insert("away".into(), 2);
        });
        t.wait_ticks(10)?;

        world.sees(A, &near);
        for _ in 0..40 {
            world.change(pos, |state| state.counter += 1);
            t.frame()?;
        }
        wait_for(t, &world, &[A], pos, State::synced)?;
        let arrived = world.on_client(A, pos, State::clone).unwrap();
        t.check_equals("the counter", 43, arrived.counter);
        t.check_equals("the label", "still away", &*arrived.label);
        t.check_equals("the stack", Some(stack("diamond", 5)), arrived.stack);
        t.check_equals("the score", Some(&2), arrived.scores.get("away"));

        world.sees(B, &near);
        wait_for(t, &world, &[B], pos, State::synced)
    });
}

/// `MPBlockEntityUnwatchedSyncScenario`, its machine with a nested object.
#[test]
fn what_changed_while_nobody_watched_is_there_for_who_comes() {
    pass("block_entity_unwatched", |t| {
        let pos = BlockPos::new(41, -60, 40);
        let near = [(2, 2)];
        let world = World::open(t, machine::bench)?;
        world.place(pos, |_| ());
        world.both_see(&near);
        wait_for(t, &world, &[A, B], pos, described)?;

        world.both_see(&[]);
        for client in [A, B] {
            t.wait_until("the block is gone", |_| {
                world.on_client(client, pos, |_| ()).is_none()
            })?;
        }
        world.change(pos, |state| state.energy -= 1);
        t.wait_ticks(10)?;

        let saves = world.saves(pos);
        saves.set(0);
        world.change(pos, |state| {
            state.tier = 5;
            state.logic.state.borrow_mut().progress = 10;
            state.logic.state.borrow_mut().working = true;
            state.import_items.slots[0] = Some(stack("iron_ingot", 33));
            state.tank.fill(500);
        });
        t.wait_ticks(10)?;
        t.check("it is to be saved", saves.get() > 0);
        let waits = |block: &Bench| block.storage().has_dirty_sync_fields();
        t.check("and waits", world.on_server(pos, waits));
        world.change(pos, |state| {
            state.logic.state.borrow_mut().progress = 20;
            state.export_items.slots[0] = Some(stack("gold_ingot", 4));
        });
        t.wait_ticks(10)?;

        world.sees(A, &near);
        for i in 0..40 {
            world.change(pos, |state| {
                state.logic.state.borrow_mut().progress += 1;
                state.import_items.at(0).count -= i % 2;
            });
            t.frame()?;
        }
        wait_for(t, &world, &[A], pos, described)?;
        let arrived = world.on_client(A, pos, described).unwrap();
        t.check_equals("the progress", json!(60), arrived["progress"].clone());
        t.check_equals("the input", json!(13), arrived["input"]["count"].clone());

        world.sees(B, &near);
        wait_for(t, &world, &[B], pos, described)
    });
}

/// `TestBlockEntity`, as far as the scenario looks at it.
#[derive(Default)]
struct Number {
    int_value: i32,
}

fn number(pos: BlockPos) -> Placed<Number> {
    let mut fields = FieldHolder::new("TestBlockEntity");
    fields.push(Rc::new(key!(Number, int_value).persisted().dest_sync()));
    let increment = RpcMethodMeta::new("increment", vec![]);
    let increment = RpcMethod::new(increment, |state: &Shared<Number>, _, _| {
        state.borrow_mut().int_value += 1;
    });
    fields.push_rpc(increment);
    let block = BlockEntityHolder::new(Rc::default(), &fields, pos, || (), || ());
    (block, Rc::default())
}

/// The menu of `TestBlockEntity` on one client: a number, and a button that has the server add one to it.
/// The number is a data binding in Java, and the button an event of `gui.sync`. Here the label asks the block of
/// its own side and the button calls that of the other, for it is the block's sync this is about.
/// [`ldlib2::gui::sync`] is tested where it is.
fn open_menu(
    t: &mut TestContext,
    world: &Rc<World<Number>>,
    client: usize,
    pos: BlockPos,
) -> Result<(), Failure> {
    let ui = t.stage.load(
        r#"<ui><root style="width: 100; height: 40">
            <text id="int_value_label" style="width: 60; height: 10"/>
            <button id="btn_inc" text="+" style="width: 20; height: 14"/>
        </root></ui>"#,
    )?;
    let label = ui.root.find("int_value_label").unwrap();
    let shown = Rc::clone(world);
    ui.root.on(EventKind::Tick, move |_| {
        if let Some(value) = shown.on_client(client, pos, |state| state.int_value) {
            let label = label.widget::<TextElement>().unwrap();
            label.set_text(Text::literal(value.to_string()));
        }
    });
    let clicked = Rc::clone(world);
    let increment = ui.root.find("btn_inc").unwrap();
    let button = increment.widget::<Button>().unwrap();
    button.on_click(move |_| clicked.call_server(client, pos, "increment", &[]));
    t.open("the menu", ui)
}

/// `MPSyncSmokeScenario`: a click of one player is seen by the other.
#[test]
fn a_click_of_one_player_is_seen_by_the_other() {
    pass("sync_smoke", |t| {
        let pos = BlockPos::new(2, -60, 2);
        let world = World::open(t, number)?;
        world.place(pos, |state| state.int_value = 42);
        world.both_see(&[(0, 0)]);
        wait_for(t, &world, &[A, B], pos, |state| state.int_value)?;
        t.as_role("A", |t| {
            open_menu(t, &world, A, pos)?;
            t.wait_for_text("#int_value_label", "42")?;
            t.click("#btn_inc")?;
            t.wait_for_text("#int_value_label", "43")
        })?;
        let on_server = world.on_server(pos, |block| block.state().borrow().int_value);
        t.check_equals("the server has it", 43, on_server);
        t.as_role("B", |t| {
            open_menu(t, &world, B, pos)?;
            t.wait_for_text("#int_value_label", "43")
        })?;
        let on_b = world.on_client(B, pos, |state| state.int_value);
        t.check_equals("and so has the other client", Some(43), on_b);
        Ok(())
    });
}
