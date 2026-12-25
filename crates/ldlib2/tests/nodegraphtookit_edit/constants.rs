//! `PortConstantTest` — what is written into a port, while the node around it is defined anew.
//!
//! What Java checks by asking whether a constant is the same object, or has the same codec object, is asked of
//! what it holds and what the codec does. Two of the twelve are not here:
//!
//! - `aPortRetypedFromOutsideTheDefinitionIsRedefined` reaches for a protected method by reflection, to
//!   change the type of a port behind its node's back. A port is only handed out to be read here, so there is
//!   no back. It would have caught a node that believes a port over its own definition.
//! - `aListenerMayReplaceTheListenersWhileNotified` is about the listeners of a constant, which it does not
//!   have, see `nodegraph::types`. It would have caught a list that is changed while it is walked.

use std::rc::Rc;

use ldlib2::nodegraph::*;
use ldlib2::syncdata::PersistedSerializable;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::nodes::*;

/// `constantTag` — how the first node of a class saved what `port` holds.
#[track_caller]
fn saved_constant<'a>(saved: &'a mut Value, class: &str, port: &str) -> &'a mut Value {
    let nodes = saved["nodes"].as_array_mut().unwrap();
    let node = nodes.iter_mut().find(|node| node["nodeClass"] == class);
    &mut node.unwrap()["inputConstants"][port]
}

fn saved_value(graph: &GraphModel, class: &str, port: &str) -> Value {
    saved_constant(&mut graph.to_value(), class, port)["value"].clone()
}

/// `setSavedOption` — as if it had been saved with that option.
#[track_caller]
fn set_saved_option(saved: &mut Value, class: &str, option: &str, value: bool) {
    let constant = saved_constant(saved, class, &format!("option_{option}"));
    assert!(constant["value"].is_boolean(), "{constant}");
    constant["value"] = json!(value);
}

/// Whether a port has `OWN_CODEC`.
fn has_own_codec(constant: &Constant) -> bool {
    let codec = constant.codec.as_ref();
    codec.and_then(|codec| codec.encode(&json!("x"))) == Some(json!({"own": "x"}))
}

/// `expect`.
#[track_caller]
fn expect(graph: &GraphModel, node: Uuid, input: &str, expected: impl Into<Value>) {
    let constant = constant(graph, node, input);
    assert!(!constant.read_failed);
    assert_eq!(constant.value, expected.into());
}

const RETYPED: &str = "retyped_port_test";
const SETTINGS: &str = "option_settings_test";
const NARROWING: &str = "narrowing_port_test";

/// `aRetypedPortKeepsItsSettings`.
#[test]
fn a_retyped_port_keeps_its_settings() {
    let mut graph = graph();
    let retyped = node(&mut graph, RETYPED, 0.0, 0.0);
    set_input(&mut graph, retyped, "coded", "kept");
    set_option(&mut graph, retyped, "tagged", true);

    let port = graph.port(&PortKey::input(retyped, "coded")).unwrap();
    assert_eq!(port.data_type, TAGGED);
    let coded = constant(&graph, retyped, "coded");
    assert_eq!(coded.type_handle, TAGGED);
    assert_eq!(
        (&coded.value, &coded.default),
        (&json!("kept"), &json!("d"))
    );
    assert!(has_own_codec(coded));
    let not_saved = constant(&graph, retyped, "not_saved");
    assert_eq!(not_saved.type_handle, TAGGED);
    assert!(!not_saved.serialized);

    assert_eq!(
        saved_value(&graph, RETYPED, "coded"),
        json!({"own": "kept"})
    );
    expect(&reload(&graph), retyped, "coded", "kept");
}

/// `aPortsSettingsFollowItsOptions`.
#[test]
fn a_ports_settings_follow_its_options() {
    let mut graph = graph();
    let settings = node(&mut graph, SETTINGS, 0.0, 0.0);
    set_input(&mut graph, settings, "p", "abc");

    set_option(&mut graph, settings, "coded", true);
    assert!(has_own_codec(constant(&graph, settings, "p")));
    assert_eq!(saved_value(&graph, SETTINGS, "p"), json!({"own": "abc"}));
    expect(&reload(&graph), settings, "p", "abc");
    set_option(&mut graph, settings, "coded", false);
    assert!(constant(&graph, settings, "p").codec.is_none());
    assert_eq!(saved_value(&graph, SETTINGS, "p"), json!("abc"));

    set_option(&mut graph, settings, "not_saved", true);
    assert!(!constant(&graph, settings, "p").serialized);
    expect(&graph, settings, "p", "abc");
    let mut saved = graph.to_value();
    let written = saved_constant(&mut saved, SETTINGS, "p");
    assert!(written.get("type").is_some() && written.get("value").is_none());
    set_option(&mut graph, settings, "not_saved", false);
    assert_eq!(saved_value(&graph, SETTINGS, "p"), json!("abc"));

    set_option(&mut graph, settings, "defaulted", true);
    assert_eq!(constant(&graph, settings, "p").default, json!("dflt"));
    expect(&graph, settings, "p", "abc");
    set_option(&mut graph, settings, "defaulted", false);
    assert_eq!(constant(&graph, settings, "p").default, json!(""));
    expect(&graph, settings, "p", "abc");
}

/// `aValueSavedBeforeThePortHadACodecStillLoads`, the first half: one it accepts.
#[test]
fn a_value_saved_before_the_port_had_a_codec_still_loads() {
    let mut graph = graph();
    let settings = node(&mut graph, SETTINGS, 0.0, 0.0);
    set_input(&mut graph, settings, "p", "abc");
    let retyped = node(&mut graph, RETYPED, 200.0, 0.0);
    set_input(&mut graph, retyped, "gains_codec", "x");
    let mut saved = graph.to_value();
    set_saved_option(&mut saved, SETTINGS, "coded", true);
    set_saved_option(&mut saved, SETTINGS, "defaulted", true);
    set_saved_option(&mut saved, RETYPED, "tagged", true);

    let loaded = load(TestGraph::new(), &saved);
    expect(&loaded, settings, "p", "abc");
    let p = constant(&loaded, settings, "p");
    assert!(has_own_codec(p));
    assert_eq!(p.default, json!("dflt"));
    expect(&loaded, retyped, "gains_codec", "x");
    let gains = constant(&loaded, retyped, "gains_codec");
    assert_eq!(gains.type_handle, TAGGED);
    assert!(has_own_codec(gains));
    assert_eq!(saved_value(&loaded, SETTINGS, "p"), json!({"own": "abc"}));
}

/// `aValueSavedBeforeThePortHadACodecStillLoads`, the second half: one codec checks both ways, the other only
/// what it reads.
#[test]
fn a_value_the_new_codec_rejects_fails_until_it_is_set() {
    for option in ["limited", "read_limited"] {
        for value in ["abc", "toolong"] {
            let mut graph = graph();
            let limited = node(&mut graph, SETTINGS, 0.0, 0.0);
            set_input(&mut graph, limited, "p", value);
            let mut saved = graph.to_value();
            set_saved_option(&mut saved, SETTINGS, option, true);
            let mut loaded = load(TestGraph::new(), &saved);
            if value.len() <= 3 {
                expect(&loaded, limited, "p", value);
                continue;
            }
            let p = constant(&loaded, limited, "p");
            assert!(p.read_failed, "{value} under {option}");
            assert_eq!(p.value, p.default);
            set_input(&mut loaded, limited, "p", "ok");
            expect(&loaded, limited, "p", "ok");
        }
    }
}

/// `aSavedDefaultTheCodecRejectsIsLeftBehind`.
#[test]
fn a_saved_default_the_codec_rejects_is_left_behind() {
    let mut graph = graph();
    let settings = node(&mut graph, SETTINGS, 0.0, 0.0);
    set_option(&mut graph, settings, "defaulted", true);
    set_input(&mut graph, settings, "p", "abc");
    let mut saved = graph.to_value();
    let written = saved_constant(&mut saved, SETTINGS, "p");
    assert_eq!(written["defaultValue"], "dflt");
    set_saved_option(&mut saved, SETTINGS, "defaulted", false);
    set_saved_option(&mut saved, SETTINGS, "limited", true);

    let loaded = load(TestGraph::new(), &saved);
    expect(&loaded, settings, "p", "abc");
    assert_eq!(constant(&loaded, settings, "p").default, json!(""));
}

/// `aSavedDefaultThatCannotBeReadCostsThePortNothing`.
#[test]
fn a_saved_default_that_cannot_be_read_costs_the_port_nothing() {
    for is_coded in [false, true] {
        for (default, is_readable) in [(json!({"not": 1}), false), (json!("stale"), true)] {
            let mut graph = graph();
            let settings = node(&mut graph, SETTINGS, 0.0, 0.0);
            set_input(&mut graph, settings, "p", "abc");
            let mut saved = graph.to_value();
            let written = saved_constant(&mut saved, SETTINGS, "p");
            written["defaultValue"] = default;
            let alone = Constant::load(written, graph.graph().types()).unwrap();
            assert_eq!(alone.read_failed, !is_readable);
            if is_coded {
                set_saved_option(&mut saved, SETTINGS, "coded", true);
            }
            let loaded = load(TestGraph::new(), &saved);
            expect(&loaded, settings, "p", "abc");
            assert_eq!(constant(&loaded, settings, "p").default, json!(""));
        }
    }
}

/// `aWidenedPortKeepsWhatTheGraphConverts`.
#[test]
fn a_widened_port_keeps_what_the_graph_converts() {
    let kinds: [(fn() -> TestGraph, f64); 2] = [(TestGraph::narrowing, 1.5), (TestGraph::new, 2.0)];
    for (kind, expected) in kinds {
        let mut graph = kind().model();
        let narrowing = node(&mut graph, NARROWING, 0.0, 0.0);
        set_option(&mut graph, narrowing, "narrow", true);
        set_input(&mut graph, narrowing, "n", 1.5);
        let mut saved = graph.to_value();
        set_saved_option(&mut saved, NARROWING, "narrow", false);
        set_option(&mut graph, narrowing, "narrow", false);
        for graph in [graph, load(kind(), &saved)] {
            assert_eq!(constant(&graph, narrowing, "n").type_handle, NUMBER);
            expect(&graph, narrowing, "n", expected);
        }
    }
}

/// More than a float can hold, though any number can be it.
const TOO_LARGE: f64 = 1e300;

/// `narrowed`.
#[track_caller]
fn expect_narrowed(graph: &GraphModel, node: Uuid, expected: f64) {
    assert_eq!(constant(graph, node, "n").type_handle, TypeHandle::FLOAT);
    expect(graph, node, "n", expected);
}

/// `aValueTheNarrowedPortCannotHoldIsAdaptedInSession`.
///
/// **What differs.** In Java 1.5 is a `Double`, and a constant of floats holds none, so that without the
/// graph's help the default takes its place. A value has no such class here, and what a type can hold is what
/// its editor lets one write, see `nodegraph::types`. So 1.5 stays, and what a float cannot hold is a number
/// that is too large for one.
#[test]
fn a_value_the_narrowed_port_cannot_hold_is_the_default_in_session() {
    let kinds: [fn() -> TestGraph; 2] = [TestGraph::narrowing, TestGraph::new];
    for kind in kinds {
        for (value, expected) in [(1.5, 1.5), (TOO_LARGE, 2.0)] {
            let mut graph = kind().model();
            let narrowing = node(&mut graph, NARROWING, 0.0, 0.0);
            set_input(&mut graph, narrowing, "n", value);
            set_option(&mut graph, narrowing, "narrow", true);
            expect_narrowed(&graph, narrowing, expected);
        }
    }
    // One without a value, which a number cannot be: it has the default from the start.
    let mut graph = TestGraph::narrowing().model();
    let narrowing = node(&mut graph, NARROWING, 0.0, 0.0);
    assert!(!graph.set_port_value(&PortKey::input(narrowing, "n"), &Value::Null));
    set_option(&mut graph, narrowing, "narrow", true);
    expect_narrowed(&graph, narrowing, 2.0);
}

/// `aValueTheNarrowedPortCannotHoldIsAdaptedOnLoad`, with the same difference. Either way the wire stays.
#[test]
fn a_value_the_narrowed_port_cannot_hold_does_not_cost_it_its_wire() {
    let kinds: [fn() -> TestGraph; 2] = [TestGraph::narrowing, TestGraph::new];
    for kind in kinds {
        for (value, expected) in [(1.5, 1.5), (TOO_LARGE, 2.0)] {
            let mut graph = graph();
            let source = node(&mut graph, "ev_accessor_float", 0.0, 0.0);
            let narrowing = node(&mut graph, NARROWING, 200.0, 0.0);
            set_input(&mut graph, narrowing, "n", value);
            wire(&mut graph, source, narrowing, "n");
            assert_eq!(saved_value(&graph, NARROWING, "n"), json!({"n": value}));
            let mut saved = graph.to_value();
            set_saved_option(&mut saved, NARROWING, "narrow", true);

            let loaded = load(kind(), &saved);
            expect_narrowed(&loaded, narrowing, expected);
            let wires = loaded.wires_for_port(&PortKey::input(narrowing, "n"));
            assert_eq!(wires.len(), 1);
        }
    }
}

/// `aRetypedOptionStillRedefinesTheNode`.
#[test]
fn a_retyped_option_still_redefines_the_node() {
    let definition = Rc::new(Narrowing::default());
    let kind = TestGraph::narrowing().with_narrowing(&definition);
    let mut graph = kind.model();
    let narrowing = node(&mut graph, NARROWING, 0.0, 0.0);
    set_option(&mut graph, narrowing, "amount", 1.5);
    definition.narrows_amount.set(true);
    assert!(graph.define_node(narrowing));
    let amount = constant(&graph, narrowing, "option_amount");
    assert_eq!(amount.type_handle, TypeHandle::FLOAT);
    assert_eq!(amount.value, json!(1.5));

    let before = definition.definitions.get();
    set_option(&mut graph, narrowing, "amount", 2.5);
    assert_eq!(definition.definitions.get(), before + 1);
}

/// `aCopyHoldsItsOwnValueAndKeepsTheSettings`. A copy is a clone, and the part of a port has no constant to
/// copy, so what Java asks of a `SubPortCustomConstant` is not asked.
#[test]
fn a_copy_holds_its_own_value_and_keeps_the_settings() {
    let graph = graph();
    let types = graph.graph().types();
    let mut original = Constant::new(TypeHandle::STRING, types);
    assert!(original.try_set(&json!("original"), types));
    original.default = json!("fallback");
    original.codec = Some(own_codec());
    original.serialized = false;

    let mut copy = original.clone();
    assert_eq!(copy, original);
    assert_eq!(copy.default, json!("fallback"));
    assert!(has_own_codec(&copy) && !copy.serialized);
    assert!(copy.try_set(&json!("changed"), types));
    assert_eq!(original.value, json!("original"));
}
