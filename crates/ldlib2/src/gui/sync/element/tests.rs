use std::cell::Cell;

use glam::Vec2;
use serde_json::{Value, json};

use super::super::{
    DataBindingBuilder, DataProvider, RpcEvent, SyncStrategy, UISyncManagerHolder, bind,
    bind_data_source, unbind,
};
use super::*;
use crate::gui::ui::elements::controls::{BindableValue, Switch};
use crate::gui::ui::elements::fixture::{Bench, click, of};
use crate::gui::ui::elements::{Bindable, Bound};
use crate::gui::ui::widget::ModularUI;
use crate::networking::UiPacket;
use crate::syncdata::{Reader, Writer};

type Wire = Rc<RefCell<Vec<UiPacket>>>;
type Log = Rc<RefCell<Vec<String>>>;

/// One UI, twice.
struct Menu {
    client: ModularUI,
    server: ModularUI,
    /// What each sent that has not arrived.
    up: Wire,
    down: Wire,
}

impl Menu {
    /// `build` is called for each side, as a menu is made in Java, and told whether it is for the client.
    fn open(bench: &Bench, build: impl Fn(&UIElement, bool)) -> Self {
        let side = |is_remote: bool| {
            let root = bench.kit.element("root", "width: 200; height: 100");
            build(&root, is_remote);
            let ui = bench.kit.run(&root, 200, 100, "");
            let wire = Wire::default();
            let sent = Rc::clone(&wire);
            let send = move |packet| sent.borrow_mut().push(packet);
            ui.sync_manager().connect(send);
            (ui, wire)
        };
        let ((client, up), (server, down)) = (side(true), side(false));
        let mut writer = Writer::new();
        server.write_initial_data(&mut writer);
        let mut reader = Reader::new(writer.as_bytes());
        assert_eq!(client.read_initial_data(&mut reader), []);
        Self {
            client,
            server,
            up,
            down,
        }
    }

    /// Lets everything that was sent arrive, and what is sent for that, and says how many packets it was.
    #[track_caller]
    fn deliver(&self) -> usize {
        let mut count = 0;
        loop {
            let (up, down) = (self.up.take(), self.down.take());
            if up.is_empty() && down.is_empty() {
                return count;
            }
            count += up.len() + down.len();
            for packet in up {
                assert_eq!(packet.execute(&self.server), []);
            }
            for packet in down {
                assert_eq!(packet.execute(&self.client), []);
            }
        }
    }

    /// A tick of both, before and after which everything arrives.
    #[track_caller]
    fn tick(&self) -> usize {
        let before = self.deliver();
        self.client.tick();
        self.server.tick_server();
        before + self.deliver()
    }
}

fn child(bench: &Bench, parent: &UIElement, id: &str) -> UIElement {
    bench.kit.child(parent, id, "width: 20; height: 20")
}

fn names(ui: &ModularUI) -> Vec<String> {
    let mut writer = Writer::new();
    ui.write_initial_data(&mut writer);
    let mut reader = Reader::new(writer.as_bytes());
    let count = reader.read_var_int();
    let entry = |_| {
        reader.read_var_int();
        let name = reader.read_str();
        reader.read_bytes();
        name
    };
    (0..count).map(entry).collect()
}

/// The rest of `SyncHookScenario`: a widget on the client, and what it is about on the server.
#[test]
fn a_widget_follows_the_server_and_the_server_a_widget() {
    let bench = Bench::new();
    let flags = [false, true].map(|_| Rc::new(Cell::new(false)));
    let counters = [0, 0].map(|n| Rc::new(Cell::new(n)));
    let menu = Menu::open(&bench, |root, is_remote| {
        let flag = Rc::clone(&flags[usize::from(is_remote)]);
        let counter = Rc::clone(&counters[usize::from(is_remote)]);
        let shown = bench.tools.element(BindableValue::default());
        shown.set_id("shown");
        root.add_child(&shown);
        let count = Rc::clone(&counter);
        let binding = DataBindingBuilder::s2c(move || json!(count.get())).name("counter");
        assert!(bind::<BindableValue>(&shown, &binding.build(is_remote)));

        let button = child(&bench, root, "button");
        button.on_server(EventKind::MouseDown, move |_| {
            counter.set(counter.get() + 1)
        });

        let switch = bench.tools.element(Switch::new(&bench.tools));
        switch.set_id("switch");
        root.add_child(&switch);
        let set = Rc::clone(&flag);
        let binding = DataBindingBuilder::new(move || flag.get(), move |on| set.set(on));
        let binding = binding.name("flag").build(is_remote);
        assert!(bind::<Switch>(&switch, &binding));
        assert!(!bind::<Switch>(&button, &binding), "it is no switch");
    });
    let shown = menu.client.find("shown").unwrap();
    let shown = || of::<BindableValue>(&shown).value();
    let switch = menu.client.find("switch").unwrap();
    assert_eq!((shown(), menu.tick()), (json!(0), 0));

    let press = |id: &str| {
        let at = menu.client.find(id).unwrap().position() + Vec2::splat(5.0);
        click(&menu.client, at.x, at.y);
    };
    press("button");
    assert_eq!(menu.tick(), 2, "a click, and the number");
    assert_eq!([&counters[0], &counters[1]].map(|n| n.get()), [1, 0]);
    assert_eq!(shown(), json!(1));

    press("switch");
    assert!(of::<Switch>(&switch).value());
    assert_eq!(menu.tick(), 1);
    assert_eq!([&flags[0], &flags[1]].map(|on| on.get()), [true, false]);
    assert_eq!(menu.tick(), 1, "and once back");
    assert_eq!(menu.tick(), 0);
    flags[0].set(false);
    menu.tick();
    assert!(!of::<Switch>(&switch).value());
}

#[test]
fn what_an_element_has_comes_and_goes_with_it() {
    let bench = Bench::new();
    let root = bench.kit.element("root", "width: 100; height: 100");
    let value = |name: &str| SyncValue::new(name, 0);
    let (outer, inner) = (
        child(&bench, &root, "outer"),
        bench.kit.element("inner", ""),
    );
    let (a, b, c) = (value("a"), value("b"), value("c"));
    inner.add_sync_value(&c);
    outer.add_child(&inner);
    root.add_sync_value(&a).add_sync_value(&a);
    outer.add_sync_value(&b);
    let ui = bench.show(&root);
    assert_eq!(
        names(&ui),
        ["a", "b", "c"],
        "from an element to what is in it"
    );

    assert!(outer.remove_self());
    assert_eq!(names(&ui), ["a"]);
    root.add_child(&outer);
    assert_eq!(names(&ui), ["a", "b", "c"]);
    inner.remove_sync_value(&c).add_sync_value(&value("d"));
    root.remove_sync_value(&a);
    assert_eq!(names(&ui), ["b", "d"]);

    let other = bench.show(&bench.kit.element("other", "width: 10; height: 10"));
    other.root().add_child(&outer);
    assert_eq!(
        (names(&ui).len(), names(&other)),
        (0, vec!["b".into(), "d".into()])
    );
    other.close();
    assert!(names(&other).is_empty());
}

#[test]
fn an_emitter_sends_from_the_ui_its_element_is_in() {
    let bench = Bench::new();
    let log = Log::default();
    let emitters = Rc::new(RefCell::new(Vec::new()));
    let menu = Menu::open(&bench, |root, is_remote| {
        let heard = Rc::clone(&log);
        let event = RpcEvent::new(move |name: String| {
            heard.borrow_mut().push(format!("{is_remote} {name}"));
            name.len()
        });
        emitters.borrow_mut().push(root.add_rpc_event(&event));
    });
    let emitters = emitters.take();
    let heard = Rc::clone(&log);
    let answer = move |length: usize| heard.borrow_mut().push(format!("{length} long"));
    assert!(emitters[0].request("up".to_owned(), answer));
    assert_eq!(menu.deliver(), 2);
    assert!(emitters[1].send("down".to_owned()));
    menu.deliver();
    assert_eq!(*log.borrow(), ["false up", "2 long", "true down"]);

    menu.client.root().remove_rpc_event(emitters[0].event());
    assert!(!emitters[0].send(String::new()));
    menu.server.close();
    assert!(!emitters[1].send(String::new()) && !emitters[1].request(String::new(), |_| {}));
}

#[test]
fn a_message_is_for_the_same_element_on_the_other_side() {
    let bench = Bench::new();
    let log = Log::default();
    let menu = Menu::open(&bench, |root, is_remote| {
        for id in ["one", "two"] {
            let element = child(&bench, root, id);
            let heard = Rc::clone(&log);
            element.on_message("say", move |data| {
                let line = format!("{is_remote} {id} {}", data["text"]);
                heard.borrow_mut().push(line);
            });
        }
        child(&bench, root, "deaf");
    });
    let data = |text: &str| CompoundTag::from_iter([("text".to_owned(), json!(text))]);
    let find = |ui: &ModularUI, id: &str| ui.find(id).unwrap();
    assert!(find(&menu.client, "two").send_message("say", data("up")));
    assert!(find(&menu.server, "one").send_message("say", data("down")));
    assert!(find(&menu.server, "one").send_message("something else", data("")));
    assert_eq!(menu.deliver(), 3);
    assert_eq!(*log.borrow(), ["false two \"up\"", "true one \"down\""]);

    // This would shift the number of every event that is added later, had it made one.
    assert!(!find(&menu.server, "deaf").send_message("say", data("")));
    let heard = Rc::clone(&log);
    let late = RpcEvent::new(move |()| heard.borrow_mut().push("late".to_owned()));
    let emitters = [&menu.client, &menu.server].map(|ui| ui.root().add_rpc_event(&late));
    assert!(emitters[0].send(()));
    menu.deliver();
    assert_eq!(log.borrow().last().unwrap(), "late");

    let two = find(&menu.server, "two");
    let mut extra = two.on_message("say", |_| panic!("it was unsubscribed"));
    extra.unsubscribe();
    find(&menu.client, "two").send_message("say", data("again"));
    menu.deliver();
    assert_eq!(log.borrow().last().unwrap(), "false two \"again\"");
}

#[test]
fn a_server_hears_what_a_user_does_to_an_element() {
    let bench = Bench::new();
    let log = Log::default();
    let menu = Menu::open(&bench, |root, is_remote| {
        let button = child(&bench, root, "button");
        let note = |what: &'static str| {
            let log = Rc::clone(&log);
            move |event: &UIEvent| {
                assert!(!is_remote, "only the server is told");
                assert_eq!(event.current, event.target);
                let line = format!("{what} {} {}", event.current.id(), event.position);
                log.borrow_mut().push(line);
            }
        };
        root.on_server_capture(EventKind::MouseDown, note("down through"));
        root.on_server(EventKind::MouseDown, note("up through"));
        button.on_server(EventKind::MouseDown, note("at"));
        button.on_server(EventKind::MouseDown, note("again at"));
        for kind in [
            EventKind::Added,
            EventKind::HoverTooltips,
            EventKind::FocusIn,
        ] {
            button.on_server(kind, note("never"));
        }
        let text = Rc::clone(&log);
        button.set_focusable(true);
        button.on_server(EventKind::KeyDown, move |event| {
            let (key, modifiers) = (event.key_code, event.modifiers);
            let line = format!("{key} {} {}", modifiers.shift, modifiers.ctrl);
            text.borrow_mut().push(line);
        });
    });
    let button = menu.client.find("button").unwrap();
    let at = button.position() + Vec2::splat(1.0);
    click(&menu.client, at.x, at.y);
    assert_eq!(
        menu.deliver(),
        3,
        "one packet for each element that is on the way"
    );
    let line = |what: &str, id: &str| format!("{what} {id} {at}");
    assert_eq!(
        log.take(),
        [
            line("down through", "root"),
            line("at", "button"),
            line("again at", "button"),
            line("up through", "root"),
        ]
    );

    menu.client.tooltips();
    menu.client.request_focus(Some(&button));
    let held = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    menu.client.key_pressed(65, 30, held);
    menu.deliver();
    assert_eq!(log.take(), ["65 true false"]);

    // What a listener of the target sends by itself is there before the event is.
    for ui in [&menu.client, &menu.server] {
        let heard = Rc::clone(&log);
        let button = ui.find("button").unwrap();
        button.on_message("said", move |_| {
            heard.borrow_mut().push("message".to_owned())
        });
    }
    let mut says = button.on(EventKind::MouseDown, |event| {
        event.current.send_message("said", CompoundTag::new());
    });
    click(&menu.client, at.x, at.y);
    menu.deliver();
    assert_eq!(
        log.take(),
        [
            line("down through", "root"),
            "message".to_owned(),
            line("at", "button"),
            line("again at", "button"),
            line("up through", "root"),
        ]
    );
    says.unsubscribe();

    // Who stops it here keeps it from the server's listeners further on.
    button.on(EventKind::MouseDown, UIEvent::stop_propagation);
    click(&menu.client, at.x, at.y);
    assert_eq!(menu.deliver(), 2);
    assert_eq!(log.borrow().len(), 3);
}

#[test]
fn a_server_ticks_its_own_listeners() {
    let bench = Bench::new();
    let log = Log::default();
    let menu = Menu::open(&bench, |root, is_remote| {
        let (outer, inner) = (child(&bench, root, "outer"), child(&bench, root, "inner"));
        inner.remove_self();
        outer.add_child(&inner);
        for element in [&outer, &inner] {
            let heard = Rc::clone(&log);
            element.on_server(EventKind::Tick, move |event| {
                assert!(!is_remote);
                heard.borrow_mut().push(event.current.id().to_string());
            });
            let heard = Rc::clone(&log);
            element.on(EventKind::Tick, move |_| {
                assert!(is_remote);
                heard.borrow_mut().push("client".to_owned());
            });
        }
    });
    menu.server.tick_server();
    assert_eq!(log.take(), ["inner", "outer"]);
    assert_eq!(menu.server.ticks(), 1);
    menu.server.find("inner").unwrap().set_active(false);
    menu.server.tick_server();
    assert_eq!(log.take(), ["outer"]);
    menu.client.tick();
    assert_eq!(log.take(), ["client", "client"]);
    assert_eq!(menu.deliver(), 0);
}

/// `bind` and `unbind` on their own.
#[test]
fn a_widget_is_the_source_only_where_there_is_no_other() {
    let bench = Bench::new();
    let make = || bench.tools.element(Switch::new(&bench.tools));
    let own = Rc::new(Cell::new(false));
    let build = |is_remote| DataBindingBuilder::new(|| false, |_| {}).build(is_remote);

    let (switch, binding) = (make(), build(true));
    assert!(bind::<Switch>(&switch, &binding));
    binding.source().set(true);
    assert!(of::<Switch>(&switch).value());
    assert_eq!(binding.source().get(), Some(true));
    unbind(&make(), &binding);
    assert!(!binding.source().is_empty(), "that was another");
    let source = binding.source();
    unbind(&switch, &binding);
    assert!(binding.source().is_empty());
    drop(switch);
    source.set(false);
    assert_eq!(source.get(), None, "the widget is gone");

    let (switch, binding) = (make(), build(false));
    assert!(bind::<Switch>(&switch, &binding));
    binding.source().set(true);
    assert!(
        !of::<Switch>(&switch).value(),
        "a server has its own source"
    );

    let (switch, set) = (make(), Rc::clone(&own));
    let binding = DataBindingBuilder::new(|| false, |_| {})
        .remote_setter(move |on| set.set(on))
        .s2c_strategy(SyncStrategy::Always)
        .build(true);
    assert!(bind::<Switch>(&switch, &binding));
    binding.source().set(true);
    assert!(own.get() && !of::<Switch>(&switch).value());
    unbind(&switch, &binding);
    assert!(!binding.source().is_empty());
}

#[test]
fn a_widget_shows_what_a_provider_has() {
    let bench = Bench::new();
    let element = bench.tools.element(BindableValue::default());
    let ui = bench.show(&element);
    let track = Rc::new(Bound::new(json!("first")));
    let provider = Rc::clone(&track) as Rc<dyn DataProvider<Value>>;
    let other = Rc::new(Bound::new(true));
    assert!(bind_data_source::<Switch>(&element, other).is_none());
    let mut subscription = bind_data_source::<BindableValue>(&element, provider).unwrap();
    let value = || of::<BindableValue>(&element).value();
    assert_eq!(value(), json!("first"));
    track.replace(json!("second"));
    ui.tick();
    assert_eq!(value(), json!("first"), "nobody was told");
    track.notify();
    assert_eq!(value(), json!("second"));

    let scroll = super::super::ScrollDataSource::new(vec![json!(1), json!(2)]).with_frequency(2);
    bind_data_source::<BindableValue>(&element, Rc::new(scroll)).unwrap();
    assert_eq!(value(), json!(1));
    ui.tick();
    assert_eq!(value(), json!(1));
    ui.tick();
    assert_eq!(value(), json!(2), "it is ticked with the element");
    subscription.unsubscribe();
    track.replace(json!("third"));
    track.notify();
    assert_eq!(value(), json!(2));
}
