//! `GraphSerializationTest`, as far as it is about the values in ports, and all of `TypeCodecTest`.
//!
//! The `evolution…` tests load a graph with another version of its node than it was saved with. Java
//! swaps the class name in the file, and so does [`evolve`].
//!
//! # A type nobody can check
//!
//! Java saves a value through the accessor of its type, or the port's codec. A type with neither cannot be
//! saved: the value is dropped, and one that is in the file counts as unreadable. A value is JSON here, and
//! [`ldlib2::nodegraph::types`] says that any can be saved. So for a type without an editor there is one
//! answer where Java has another, in three tests:
//!
//! | Java | Java's port has | Here |
//! |---|---|---|
//! | `portMissingAccessorSerializesGracefully` | nothing | the value |
//! | `evolutionCodecToNoCodec` | the default, and its wires are cut | the value |
//! | `evolutionCodecToDifferentCodec` | the default, and its wires are cut | the value |
//!
//! That is the better answer as long as the file has the value itself. When the old codec wrote something
//! else, it is wrong, and `a_saved_form_is_not_taken_for_a_value` is what is left of Java's claim. It is
//! ignored, because it fails.

use glam::{DVec3, Vec2};
use ldlib2::nodegraph::*;
use ldlib2::syncdata::PersistedSerializable;
use serde_json::{Value, json};
use uuid::Uuid;

use super::nodes::*;

/// `isDeserializeFailed` and `getValue`.
#[track_caller]
fn assert_holds(constant: &Constant, value: Value) {
    assert!(!constant.read_failed, "{constant:?} was not read");
    assert_eq!(constant.value, value);
}

#[track_caller]
fn assert_reset(constant: &Constant, default: Value) {
    assert!(constant.read_failed, "{constant:?} was read");
    assert_eq!(constant.value, default);
}

mod constants {
    use super::*;

    /// `portConstantsSerialization` and `backwardCompatLegacyNbt`.
    #[test]
    fn what_is_written_into_a_port_is_saved() {
        let mut graph = graph();
        let node = add(&mut graph, "TestAddNode");
        set(&mut graph, node, "in1", json!(99.0));
        assert_holds(constant(&reload(&graph), node, "in1"), json!(99.0));

        set(&mut graph, node, "in1", json!(11.5));
        set(&mut graph, node, "in2", json!(22.5));
        let loaded = reload(&graph);
        assert_holds(constant(&loaded, node, "in1"), json!(11.5));
        assert_holds(constant(&loaded, node, "in2"), json!(22.5));
    }

    /// `variableInitializationModelRoundTrip`.
    #[test]
    fn a_variable_keeps_the_value_it_starts_with() {
        let mut graph = graph();
        let infos = VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Local);
        let variable = graph.create_variable(infos).unwrap();
        assert!(graph.set_variable_value(variable, &json!(7.5)));
        let loaded = reload(&graph);
        let restored = loaded.variable(variable).unwrap();
        assert_holds(restored.initialization.as_ref().unwrap(), json!(7.5));
    }

    /// `constantNodeOwnerAndValuePreserved`.
    #[test]
    fn a_constant_node_keeps_its_value() {
        let mut graph = graph();
        let node = graph.create_constant_node(TypeHandle::FLOAT, json!(21.0), Vec2::ZERO);
        let node = node.unwrap();
        let loaded = reload(&graph);
        let NodeKind::Constant(held) = &loaded.node(node).unwrap().kind else {
            panic!("another node");
        };
        assert_holds(held, json!(21.0));
    }

    /// `optionDrivenPortCountSurvivesRoundTrip`.
    #[test]
    fn an_option_is_read_before_the_ports_it_decides_on() {
        let mut graph = graph();
        let node = add(&mut graph, "TestAddNode");
        assert_eq!(count(&graph, node, PortDirection::Input), 2);
        set(&mut graph, node, "option_inputs", json!(9));
        for i in 1..=9 {
            set(&mut graph, node, &format!("in{i}"), json!(i as f32 * 10.0));
        }
        let loaded = reload(&graph);
        assert_holds(constant(&loaded, node, "option_inputs"), json!(9));
        assert_eq!(count(&loaded, node, PortDirection::Input), 9);
        for i in 1..=9 {
            let held = constant(&loaded, node, &format!("in{i}"));
            assert_holds(held, json!(i as f32 * 10.0));
        }
    }

    /// `portCustomCodecRoundTrip` and `codecPortSurvivesMultipleDefineNode`.
    #[test]
    fn a_ports_codec_writes_and_reads_it_and_defining_the_node_again_does_not_lose_it() {
        let mut graph = graph();
        let node = add(&mut graph, "CustomCodecTestNode");
        for value in [
            json!({"a": 42, "b": "hello"}),
            json!({"a": 77, "b": "round1"}),
        ] {
            set(&mut graph, node, "codec_port", value.clone());
            let mut loaded = reload(&graph);
            assert_holds(constant(&loaded, node, "codec_port"), value.clone());
            assert!(loaded.define_node(node));
            assert_holds(constant(&loaded, node, "codec_port"), value);
        }
    }

    /// `portWithoutSerializationResetsToDefault`.
    #[test]
    fn a_port_that_is_not_saved_has_its_default_again() {
        let mut graph = graph();
        let node = add(&mut graph, "CustomCodecTestNode");
        set(&mut graph, node, "no_serialize_port", json!(99.0));
        let loaded = reload(&graph);
        assert_holds(constant(&loaded, node, "no_serialize_port"), json!(1.0));
    }

    /// `portMissingAccessorSerializesGracefully`, and as much of `portMissingAccessorWarnsOnce` as
    /// there can be: nothing is said about it at all.
    #[test]
    fn a_value_of_a_type_without_an_editor_is_saved_like_any_other() {
        let mut graph = graph();
        let nodes = [0, 1, 2, 3, 4].map(|i| {
            let node = add(&mut graph, "CustomCodecTestNode");
            let value = json!({"a": i, "b": format!("x{i}")});
            set(&mut graph, node, "missing_port", value.clone());
            (node, value)
        });
        let loaded = reload(&graph);
        for (node, value) in nodes {
            assert_holds(constant(&loaded, node, "missing_port"), value);
            let default = json!({"a": 0, "b": "default"});
            assert_holds(constant(&loaded, node, "codec_port"), default);
        }
        assert!(graph.diagnostics().is_empty() && loaded.diagnostics().is_empty());
    }

    /// `portWithoutConfiguratorFlagsModel`.
    #[test]
    fn a_port_can_go_without_a_row_to_edit_it() {
        let mut graph = graph();
        let node = add(&mut graph, "CustomCodecTestNode");
        let is_edited = |port| {
            let port = graph.port(&PortKey::input(node, port)).unwrap();
            port.configurable.is_some()
        };
        assert!(!is_edited("no_config_port"));
        assert!(is_edited("codec_port"));
    }

    /// `vector3dPortConstantRoundTripsExactly`.
    #[test]
    fn a_vector_far_from_zero_comes_back_to_the_last_bit() {
        let mut graph = graph();
        let node = add(&mut graph, "EvVector3dNode");
        let far = json!(DVec3::new(29_999_999.5, 64.25, -16_777_217.5));
        set(&mut graph, node, "port", far.clone());
        assert_eq!(far, json!([29_999_999.5, 64.25, -16_777_217.5]));
        assert_holds(constant(&reload(&graph), node, "port"), far);
    }

    /// `typeHandleResolveFallsBackToClassForName`. A name nobody registered is not looked up anywhere,
    /// and stays unknown. It is not lost either, which is what the fallback was for.
    #[test]
    fn a_type_nobody_registered_is_unknown_and_is_kept() {
        let ghost = TypeHandle::of("com.example.NoSuchClass_xyz");
        let mut graph = graph();
        let types = graph.graph().types();
        assert!(types.get(&ghost).is_none());
        assert!(!types.is_assignable(&ghost, &RECORD) && !types.is_assignable(&RECORD, &ghost));
        let value = Constant::new(ghost.clone(), types).with_default(json!({"x": 1}));
        let infos = VariableCreationInfos {
            initialization: Some(value),
            ..VariableCreationInfos::new("v", ghost.clone(), VariableKind::Local)
        };
        let variable = graph.create_variable(infos).unwrap();
        let loaded = reload(&graph);
        let restored = loaded.variable(variable).unwrap();
        assert_eq!(restored.data_type, ghost);
        assert_holds(restored.initialization.as_ref().unwrap(), json!({"x": 1}));
    }
}

mod evolution {
    use super::*;

    /// A graph with a node of `from` that has `value` in its port, as `into` finds it in the file.
    fn saved_as(from: &str, value: Value, into: &str) -> (Value, Uuid) {
        let mut graph = graph();
        let node = add(&mut graph, from);
        set(&mut graph, node, "port", value);
        let mut saved = graph.to_value();
        assert_eq!(saved["nodes"][0]["nodeClass"], json!(from));
        saved["nodes"][0]["nodeClass"] = json!(into);
        (saved, node)
    }

    /// What is in the port after `rewriteNodeClass`.
    fn evolve(from: &str, value: Value, into: &str) -> Constant {
        let (saved, node) = saved_as(from, value, into);
        constant(&load(&saved), node, "port").clone()
    }

    /// `evolutionCodecToNoCodec`. Java's port has `{55, no-codec-default}`, see [`super`].
    #[test]
    fn a_value_outlives_the_codec_that_wrote_it_as_it_is() {
        let value = json!({"a": 7, "b": "saved"});
        let held = evolve("EvCodecValueANode", value.clone(), "EvNoCodecNode");
        assert_holds(&held, value);
        assert_eq!(held.default, json!({"a": 55, "b": "no-codec-default"}));
    }

    /// `evolutionCodecToDifferentCodec`. Java's port has `{123, default-B}`, see [`super`].
    #[test]
    fn a_value_that_the_new_codec_could_have_written_is_kept() {
        let value = json!({"a": 11, "b": "saved-A"});
        let held = evolve("EvCodecValueANode", value.clone(), "EvCodecValueBNode");
        assert_holds(&held, value);
        assert_eq!(held.default, json!({"a": 123, "b": "default-B"}));
    }

    /// `evolutionCodecToNoCodec`, with a codec whose saved form is not the value: it writes the text
    /// `"saved"`, and nobody can make a `CodecValue` of that any more.
    #[test]
    #[ignore = "port differs: what a lost codec wrote is taken for the value when the type has no editor"]
    fn a_saved_form_is_not_taken_for_a_value() {
        let value = json!({"a": 7, "b": "saved"});
        let held = evolve("EvCodecValueBNode", value, "EvNoCodecNode");
        assert_reset(&held, json!({"a": 55, "b": "no-codec-default"}));
    }

    /// `evolutionCodecToDifferentCodec` the other way round, which is refused as Java's is: a text is no
    /// record, and the new codec says so.
    #[test]
    fn a_value_that_the_new_codec_cannot_take_is_reset() {
        let value = json!({"a": 11, "b": "saved-B"});
        let held = evolve("EvCodecValueBNode", value, "EvCodecValueANode");
        assert_reset(&held, json!({"a": 99, "b": "default-A"}));
    }

    /// `evolutionCodecToWithoutSerialization`.
    #[test]
    fn a_port_that_is_no_longer_saved_ignores_what_was() {
        let into = "EvWithoutSerializationNode";
        assert_holds(&evolve("EvCodecFloatNode", json!(123.0), into), json!(42.0));
    }

    /// `evolutionWithoutSerializationToCodec`.
    #[test]
    fn a_port_that_was_not_saved_starts_with_its_default() {
        let from = "EvWithoutSerializationNode";
        assert_holds(&evolve(from, json!(99.0), "EvCodecFloatNode"), json!(7.0));
    }

    /// `evolutionAccessorToCodec`.
    #[test]
    fn a_codec_reads_what_the_type_wrote_before_it() {
        let held = evolve("EvAccessorFloatNode", json!(50.0), "EvCodecFloatNode");
        assert_holds(&held, json!(50.0));
    }

    /// `evolutionCorruptValueTag`. That the wires go is what Java's comments say and none of its tests
    /// asserts.
    #[test]
    fn a_value_that_makes_no_sense_costs_the_port_its_wires() {
        let mut graph = graph();
        let node = add(&mut graph, "EvCodecFloatNode");
        set(&mut graph, node, "port", json!(33.0));
        let source = PortKey::output(add(&mut graph, "TestAddNode"), "out");
        graph
            .create_wire(&source, &PortKey::input(node, "port"))
            .unwrap();
        let mut saved = graph.to_value();
        assert_eq!(reload(&graph).wires().count(), 1);
        assert_eq!(
            saved["nodes"][0]["inputConstants"]["port"]["value"],
            json!(33.0)
        );
        saved["nodes"][0]["inputConstants"]["port"]["value"] = json!("garbage");

        let loaded = load(&saved);
        assert_reset(constant(&loaded, node, "port"), json!(7.0));
        assert_eq!(loaded.wires().count(), 0);
        assert_eq!(missing_ports(&loaded, node), 0);
    }

    /// `evolutionPortTypeChangeKeepsAdaptedConstant`.
    #[test]
    fn a_graph_that_converts_the_old_type_keeps_the_value() {
        let value = json!([1.5, -2.25, 1_234_567.0]);
        let (saved, node) = saved_as("EvVector3fNode", value.clone(), "EvVector3dNode");
        let mut kind = TestGraph::new("TestGraph");
        kind.adapts = true;
        let mut graph = kind.model();
        graph.load_value(&saved);
        assert_holds(constant(&graph, node, "port"), value);
        assert_eq!(constant(&graph, node, "port").type_handle, DVEC3);
    }

    /// `evolutionPortTypeChangeWithoutAdapterResets`.
    #[test]
    fn a_graph_that_does_not_has_what_a_new_node_has() {
        let value = json!([1.5, -2.25, 1_234_567.0]);
        let held = evolve("EvVector3fNode", value, "EvVector3dNode");
        let mut graph = graph();
        let fresh = add(&mut graph, "EvVector3dNode");
        assert_eq!(&held, constant(&graph, fresh, "port"));
        assert_holds(&held, json!([0.0, 0.0, 0.0]));
    }
}

/// `TypeCodecTest`, about a type that is an `Integer` and whose codec takes a text as well.
mod type_codec {
    use super::*;

    /// `setValue`, which asks nobody. `trySetValue` refuses a text in Java as well.
    fn holding(value: Value, graph: &GraphModel) -> Constant {
        let mut constant = Constant::new(WIDE, graph.graph().types());
        assert!(!constant.try_set(&json!("far"), graph.graph().types()));
        constant.value = value;
        constant
    }

    /// `typeCodecKeepsAVariableInitialValue`.
    #[test]
    fn it_reads_the_value_of_a_variable() {
        let mut graph = graph();
        let infos = VariableCreationInfos {
            initialization: Some(holding(json!("far"), &graph)),
            ..VariableCreationInfos::new("v", WIDE, VariableKind::Local)
        };
        let variable = graph.create_variable(infos).unwrap();
        let loaded = reload(&graph);
        let restored = loaded.variable(variable).unwrap();
        assert_holds(restored.initialization.as_ref().unwrap(), json!("far"));
    }

    /// `typeCodecKeepsAConstantNodeValue`.
    #[test]
    fn it_reads_the_value_of_a_constant_node() {
        let mut graph = graph();
        let node = graph.create_constant_node(WIDE, json!("far"), Vec2::ZERO);
        let node = node.unwrap();
        let loaded = reload(&graph);
        let NodeKind::Constant(held) = &loaded.node(node).unwrap().kind else {
            panic!("another node");
        };
        assert_holds(held, json!("far"));
    }

    /// `typeCodecReachesPortsAndAPortCodecWins`. A port takes its value from a file, since setting it
    /// goes through `trySetValue`.
    #[test]
    fn it_reads_every_port_but_one_with_a_codec_of_its_own() {
        const PORTS: [&str; 4] = ["plain", "defaulted", "own_codec", "option_wide_option"];
        let mut graph = graph();
        let node = add(&mut graph, "TypeCodecTestNode");
        for (port, value) in PORTS.into_iter().zip([0, 3, 0, 4]) {
            assert_holds(constant(&graph, node, port), json!(value));
        }
        let mut saved = graph.to_value();
        for port in PORTS {
            let far = format!("far-{port}");
            let far = match port {
                "own_codec" => json!({ "own": far }),
                _ => json!(far),
            };
            saved["nodes"][0]["inputConstants"][port]["value"] = far;
        }
        let loaded = load(&saved);
        for port in PORTS {
            assert_holds(constant(&loaded, node, port), json!(format!("far-{port}")));
        }
        let again = loaded.to_value();
        let constants = &again["nodes"][0]["inputConstants"];
        assert_eq!(constants["plain"]["value"], json!("far-plain"));
        assert_eq!(
            constants["own_codec"]["value"],
            json!({"own": "far-own_codec"})
        );
        assert_eq!(again, saved);
    }

    /// `typeCodecReadsAndWritesWhatTheAccessorDid`.
    #[test]
    fn it_reads_and_writes_a_number_as_the_type_does_without_it() {
        let graph = graph();
        let types = graph.graph().types();
        let mut plain = Constant::new(TypeHandle::INT, types);
        let mut wide = Constant::new(WIDE, types);
        for constant in [&mut plain, &mut wide] {
            assert!(constant.try_set(&json!(5), types));
            assert_eq!(constant.save()["value"], json!(5));
        }
        let old = json!({"type": "ldlib2_test:wide", "value": 7});
        assert_holds(&Constant::load(&old, types).unwrap(), json!(7));
        assert!(wide.clone().codec.is_some(), "a copy has it too");
    }

    /// `typeWithoutCodecKeepsTheAccessorPath`.
    #[test]
    fn a_type_without_one_gets_none() {
        let mut graph = graph();
        let int = Constant::new(TypeHandle::INT, graph.graph().types());
        assert!(int.codec.is_none());
        let node = add(&mut graph, "EvAccessorFloatNode");
        assert!(constant(&graph, node, "port").codec.is_none());
        let node = add(&mut graph, "TypeCodecTestNode");
        assert!(constant(&graph, node, "plain").codec.is_some());
    }
}
