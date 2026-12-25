//! The containers of `SyncChangeDetectionTest`, with the storages that [`misc`](ldlib2::misc) has. What can be in
//! a field is asked in [`crate::changes`], of a fake. These are shared, change behind the back of whoever has
//! them, and are saved in a form of their own.

use std::rc::Rc;

use serde_json::Value;

use ldlib2::misc::{FluidHandler, FluidStorage, Handler, ItemHandler, ItemStackTransfer};
use ldlib2::syncdata::{Accessor, DynManagedKey, FieldHolder, ManagedKey};
use ldlib2::utils::xml::FluidStack;

use crate::probe::{Probe, Shared, stack};

struct Machine {
    items: Rc<ItemStackTransfer>,
    tank: Rc<FluidStorage>,
}

/// A storage in a field. It stays, and what is saved of another is loaded into it.
fn storage<T: Handler + 'static>(
    name: &str,
    field: fn(&Machine) -> &Rc<T>,
) -> Rc<dyn DynManagedKey<Machine>> {
    let key = ManagedKey::new(
        name,
        move |holder: &Shared<Machine>| field(&holder.borrow()).save(),
        Some(move |holder: &Shared<Machine>, saved: Option<Value>| {
            field(&holder.borrow()).load(&saved.unwrap_or_default());
        }),
        Accessor::unique(),
    );
    Rc::new(key.persisted().dest_sync())
}

fn water(amount: i32) -> FluidStack {
    FluidStack {
        id: "minecraft:water".into(),
        amount,
        components: Default::default(),
    }
}

fn machine(slots: usize) -> Probe<Machine> {
    let mut stacks = vec![Some(stack("iron_ingot", 4)), Some(stack("gold_ingot", 4))];
    stacks.resize(slots, None);
    let tank = FluidStorage::new(1000);
    tank.replace(Some(water(200)), false);
    let machine = Machine {
        items: Rc::new(ItemStackTransfer::of(stacks)),
        tank: Rc::new(tank),
    };
    let mut fields = FieldHolder::new("Machine");
    fields.push(storage("items", |m| &m.items));
    fields.push(storage("tank", |m| &m.tank));
    Probe::new(machine, &fields)
}

/// The cases of `items`, `tank` and `tanks` in `everyFieldKindSyncsExactlyItsChanges`.
#[test]
fn a_storage_is_synced_when_something_goes_in_or_out() {
    type Change = fn(&Machine);
    let cases: [(&str, Option<&str>, Change); 9] = [
        ("container slot set", Some("items"), |m| {
            m.items.set_stack(2, Some(stack("diamond", 3)));
        }),
        ("container slot added to", Some("items"), |m| {
            m.items.insert(1, stack("gold_ingot", 1), false);
        }),
        ("container slot emptied", Some("items"), |m| {
            m.items.extract(0, 64, false);
        }),
        ("container only asked", None, |m| {
            m.items.extract(0, 64, true);
        }),
        ("container slot set to an equal stack", None, |m| {
            m.items.set_stack(0, Some(stack("iron_ingot", 4)));
        }),
        ("tank filled", Some("tank"), |m| {
            m.tank.fill(&water(100), false);
        }),
        ("tank drained empty", Some("tank"), |m| {
            m.tank.drain_any(1000, false);
        }),
        ("tank capacity changed", Some("tank"), |m| {
            m.tank.set_capacity(2000);
        }),
        ("tank refilled with an equal copy", None, |m| {
            m.tank.replace(Some(water(200)), true);
        }),
    ];
    for (name, field, change) in cases {
        let (server, client) = (machine(3), machine(3));
        server.settle();
        server.init_client(&client);
        assert_eq!(server.sync_to(&client), None, "{name}");

        change(&server.state.borrow());
        let sent = server.sync_to(&client).map(|sent| server.names(&sent));
        assert_eq!(sent, field.map(|field| vec![field.to_owned()]), "{name}");
        for field in ["items", "tank"] {
            let (there, here) = (client.synced_value(field), server.synced_value(field));
            assert_eq!(there, here, "{name}");
        }
        assert_eq!(server.notices.get() > 0, field.is_some(), "{name}");
    }
}

/// `container resized`, of the same.
#[test]
fn a_container_has_as_many_slots_as_the_servers() {
    let (server, client) = (machine(5), machine(3));
    server.init_client(&client);
    assert_eq!(client.state.borrow().items.size(), 5);
}
