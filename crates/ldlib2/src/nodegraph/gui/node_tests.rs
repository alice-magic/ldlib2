//! Nodes, placemats and notes as they are drawn and pressed. Letters are six wide here.

use std::rc::Rc;

use glam::Vec2;
use serde_json::json;
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Hit, Request};
use super::draw::DrawItem;
use super::element::GraphCanvas;
use super::fixture::{
    Desk, graph, input, kit, node, output, pair, plain_view as view, rich_graph, texts,
};
use super::node::{NodeLook, NodePart, ValuePlace};
use super::node_preview::NodePreview;
use super::scene::NodeBox;
use crate::gui::texture::Icons;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::gui::ui::rendering::FrameInput;
use crate::gui::ui::rendering::fixture::{TestHost, drawn, outline};
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::widget::Modifiers;
use crate::nodegraph::{
    GraphModel, ModifierFlags, PortConnectorUi, TypeHandle, VariableCreationInfos, VariableKind,
};

const PLAIN: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};
const SELECTED: i32 = 0xFF48_52FF_u32 as i32;
const HIGHLIGHTED: i32 = 0xDDFF_AF00_u32 as i32;
const HOVERED: i32 = 0xAAFF_FFFF_u32 as i32;

fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
    Area::new(Vec2::new(x, y), Vec2::new(width, height))
}

fn press(view: &mut GraphView, graph: &mut GraphModel, x: f32, y: f32) {
    drag(view, graph, (x, y), (x, y));
}

fn drag(view: &mut GraphView, graph: &mut GraphModel, from: (f32, f32), to: (f32, f32)) {
    let [from, to] = [from, to].map(|(x, y)| view.viewport.to_screen(Vec2::new(x, y)));
    view.pointer_move(graph, from, PLAIN);
    assert!(view.pointer_down(graph, from, 0, PLAIN));
    view.pointer_move(graph, to, PLAIN);
    view.pointer_up(graph, to, 0, PLAIN).unwrap();
    view.lay_out(graph, &kit());
}

/// Where these textures are drawn.
fn pictures(items: &[DrawItem], wanted: &Texture) -> Vec<Area> {
    let area = |item: &DrawItem| match item {
        DrawItem::Picture { area, texture, .. } if texture.shape == wanted.shape => Some(*area),
        _ => None,
    };
    items.iter().filter_map(area).collect()
}

fn borders(items: &[DrawItem]) -> Vec<(Area, i32)> {
    let border = |item: &DrawItem| match item {
        DrawItem::Border { area, color } => Some((*area, *color)),
        _ => None,
    };
    items.iter().filter_map(border).collect()
}

/// Where a text is drawn.
#[track_caller]
fn place_of(items: &[DrawItem], wanted: &str) -> Vec2 {
    let place = |item: &DrawItem| match item {
        DrawItem::Text { text, position, .. } if text == wanted => Some(*position),
        _ => None,
    };
    items.iter().find_map(place).unwrap_or_else(|| {
        panic!("no {wanted} in {:?}", texts(items));
    })
}

mod looks {
    use super::*;

    #[test]
    fn a_node_is_a_title_above_its_ports() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 100.0, 50.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(add).unwrap();
        // The inputs take 4 + 9 + 2 + 6 + 2 + 55 + 4, and the output 4 + 18 + 2 + 9 + 4.
        assert_eq!(layout.size, Vec2::new(119.0, 53.0));
        assert_eq!(layout.title, area(0.0, 0.0, 119.0, 15.0));
        let spots: Vec<_> = layout.ports.iter().map(|spot| spot.center).collect();
        let expected = [(8.5, 26.0), (8.5, 42.0), (110.5, 26.0)].map(Vec2::from);
        assert_eq!(spots, expected);

        // The same places on the canvas, where the node is.
        let items = view.draw_all(&graph, &kit());
        let look = NodeLook::default();
        assert_eq!(
            pictures(&items, &look.title),
            [area(100.0, 50.0, 119.0, 15.0)]
        );
        assert_eq!(
            pictures(&items, &look.inputs),
            [area(100.0, 65.0, 82.0, 38.0)]
        );
        assert_eq!(
            pictures(&items, &look.body),
            [
                area(100.0, 50.0, 119.0, 53.0),
                area(182.0, 65.0, 37.0, 38.0)
            ],
            "all of it, and behind the output"
        );
        assert_eq!(texts(&items), ["Ports", "a", "0.0", "b", "0.0", "out"]);
        assert_eq!(place_of(&items, "Ports"), Vec2::new(104.0, 53.0));
        assert_eq!(place_of(&items, "a"), Vec2::new(115.0, 71.5));
        assert_eq!(place_of(&items, "out"), Vec2::new(186.0, 71.5));
    }

    #[test]
    fn the_scene_and_the_draw_list_agree_on_every_connector() {
        let mut graph = rich_graph();
        let nodes = ["Add", "Text", "Step", "Place", "Rich", "Pass"];
        for (index, class) in nodes.into_iter().enumerate() {
            // All of them in view at either zoom.
            let at = Vec2::new((index % 3) as f32 * 200.0, (index / 3) as f32 * 150.0);
            let node = node(&mut graph, class, at.x, at.y);
            if class == "Pass" {
                graph.insert_block(node, "Blend", None).unwrap();
                graph.insert_block(node, "Blend", None).unwrap();
            }
        }
        let float = VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Input);
        let variable = graph.create_variable(float).unwrap();
        graph.create_variable_node(variable, Vec2::new(0.0, 350.0));
        graph.create_constant_node(TypeHandle::INT, json!(3), Vec2::new(200.0, 350.0));
        for scale in [1.0, 1.5] {
            let mut view = view(&graph);
            view.viewport.set_scale(scale);
            view.lay_out(&graph, &kit());
            let items = view.draw_all(&graph, &kit());
            let icon = Icons::get(PortConnectorUi::DEFAULT.icon(false)).unwrap();
            let drawn: Vec<_> = pictures(&items, &icon)
                .into_iter()
                .map(Area::center)
                .collect();
            let all = graph.nodes().flat_map(|node| {
                let blocks = node.kind.blocks().iter().copied();
                blocks.chain([node.uid])
            });
            let mut count = 0;
            for node in all.filter_map(|uid| graph.node(uid)) {
                for port in node.all_ports() {
                    let shown = view.scene(&graph).is_port_shown(&port.key);
                    let Some(at) = view.scene(&graph).port_position(&port.key) else {
                        assert!(!shown, "{:?}", port.key);
                        continue;
                    };
                    let at = view.viewport.to_screen(at);
                    let is_drawn = drawn.iter().any(|dot| dot.distance(at) < 1e-3);
                    assert!(is_drawn, "{:?} at {at}: {drawn:?}", port.key);
                    assert_eq!(view.hit_test(&graph, at), Some(Hit::Port(port.key.clone())));
                    count += 1;
                }
            }
            assert_eq!(drawn.len(), count, "and there are no others");
        }
    }

    #[test]
    fn a_canvas_in_a_ui_draws_its_nodes_by_itself() {
        let mut graph = graph();
        node(&mut graph, "Add", 0.0, 0.0);
        let desk = Desk::new(graph);
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            let canvas = desk.canvas.widget::<GraphCanvas>().unwrap();
            canvas.draw(context, &mut |_, item| panic!("{item:?} was left over"));
        });
        let steps = outline(&list);
        for text in ["Ports", "a", "b", "out"] {
            assert!(steps.contains(&format!("text {text}")), "{steps:?}");
        }
    }

    #[test]
    fn a_width_that_makes_no_sense_is_not_heeded() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        for width in [f32::INFINITY, f32::NAN, -5.0] {
            graph.edit_node(add, |node| node.min_width = width);
            let mut view = view(&graph);
            view.lay_out(&graph, &kit());
            assert_eq!(
                view.layout(add).unwrap().size,
                Vec2::new(119.0, 53.0),
                "{width}"
            );
        }
    }

    #[test]
    fn a_node_without_ports_is_its_title() {
        let mut graph = rich_graph();
        let bare = node(&mut graph, "Bare", 0.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(bare).unwrap();
        // An arrow, and no letters.
        assert_eq!(layout.size, Vec2::new(20.0, 15.0));
        assert!(layout.ports.is_empty());
        assert!(view.set_area_and_fit(&graph));
    }

    impl GraphView {
        /// Whether the first look at the graph shows all of it.
        fn set_area_and_fit(&mut self, graph: &GraphModel) -> bool {
            self.set_area(graph, self.viewport.area);
            let visible = self.viewport.visible();
            let mut nodes = graph.nodes();
            nodes.all(|node| visible.covers(self.scene(graph).area(node.uid).unwrap()))
        }
    }

    #[test]
    fn a_hundred_wires_at_one_port_end_in_one_place() {
        let mut graph = graph();
        let source = node(&mut graph, "Add", 0.0, 0.0);
        for index in 0..100 {
            let at = (300.0, index as f32 * 60.0);
            let target = node(&mut graph, "Add", at.0, at.1);
            graph.create_wire(&output(source, "out"), &input(target, "a"));
        }
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let start = Vec2::new(110.5, 26.0);
        let scene = view.scene(&graph);
        assert_eq!(graph.wires().count(), 100);
        for wire in graph.wires() {
            assert_eq!(scene.wire_path(wire.uid).unwrap().points()[0], start);
        }
        let layout = view.layout(source).unwrap();
        assert_eq!(layout.ports.len(), 3, "one connector is enough");
        assert_eq!(layout.size, Vec2::new(119.0, 53.0));
        assert!(layout.ports[2].is_connected && !layout.ports[0].is_connected);
    }

    #[test]
    fn a_connected_input_has_a_full_connector_and_no_editor() {
        let mut graph = graph();
        let [_, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(second).unwrap();
        assert!(layout.ports[0].is_connected && !layout.ports[1].is_connected);
        let values = layout.parts.iter().filter_map(|(part, _)| match part {
            NodePart::Value(ValuePlace::Port(port)) => Some(port.name.as_str()),
            _ => None,
        });
        assert_eq!(values.collect::<Vec<_>>(), ["b"]);
        let icon = Icons::get(PortConnectorUi::DEFAULT.icon(true)).unwrap();
        let items = view.draw_all(&graph, &kit());
        assert_eq!(pictures(&items, &icon).len(), 2, "at both ends of the wire");
    }

    #[test]
    fn what_a_wire_is_held_over_looks_connected() {
        let mut graph = graph();
        let (first, second) = (
            node(&mut graph, "Add", 0.0, 0.0),
            node(&mut graph, "Add", 300.0, 0.0),
        );
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let at = |view: &GraphView, key| view.scene(&graph).port_position(&key).unwrap();
        let (from, to) = (
            at(&view, output(first, "out")),
            at(&view, input(second, "a")),
        );
        assert!(view.pointer_down(&graph, from, 0, PLAIN));
        view.pointer_move(&graph, to, PLAIN);
        let icon = Icons::get(PortConnectorUi::DEFAULT.icon(true)).unwrap();
        let full = pictures(&view.draw_all(&graph, &kit()), &icon);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].center(), to);
    }

    #[test]
    fn a_collapsed_node_is_its_title_and_its_wires_end_there() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        graph.edit_node(first, |node| node.collapsed = true);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(first).unwrap();
        assert_eq!(layout.size, Vec2::new(50.0, 15.0));
        assert!(layout.ports.is_empty());
        let scene = view.scene(&graph);
        assert_eq!(
            scene.wire_path(wire).unwrap().points(),
            [Vec2::new(50.0, 7.5), Vec2::new(308.5, 26.0)]
        );
        assert_ne!(view.layout(second).unwrap().size, layout.size);
    }

    #[test]
    fn vertical_ports_are_above_and_below() {
        let mut graph = graph();
        let step = node(&mut graph, "Step", 0.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(step).unwrap();
        assert_eq!(layout.size, Vec2::new(50.0, 27.0 + 15.0 + 27.0));
        assert_eq!(layout.title, area(0.0, 27.0, 50.0, 15.0));
        let spots: Vec<_> = layout.ports.iter().map(|spot| spot.center).collect();
        assert_eq!(spots, [Vec2::new(25.0, 8.5), Vec2::new(25.0, 60.5)]);
        // Folded, the title is at the top, where the wires look for it.
        graph.edit_node(step, |node| node.collapsed = true);
        view.lay_out(&graph, &kit());
        assert_eq!(
            view.layout(step).unwrap().measured(),
            NodeBox {
                offset: Vec2::ZERO,
                size: Vec2::new(50.0, 15.0),
                title_height: 15.0
            }
        );
    }

    #[test]
    fn a_colour_is_a_line_above_the_title() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let color = 0xFF11_2233_u32 as i32;
        graph.set_color(add, Some(color));
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        assert_eq!(view.layout(add).unwrap().title.size().y, 19.0);
        let line = DrawItem::Fill {
            area: area(4.0, 3.0, 111.0, 2.0),
            color,
        };
        assert!(view.draw_all(&graph, &kit()).contains(&line));
        // One nobody could see takes no room.
        graph.set_color(add, Some(0x0111_2233));
        view.lay_out(&graph, &kit());
        assert_eq!(view.layout(add).unwrap().title.size().y, 15.0);
    }

    #[test]
    fn a_node_is_as_wide_as_the_user_wants_it() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        graph.edit_node(add, |node| node.min_width = 200.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(add).unwrap();
        assert_eq!(layout.size.x, 200.0);
        // Both sides have half of what is left over.
        assert_eq!(layout.ports[2].center.x, 191.5);
        let items = view.draw_all(&graph, &kit());
        let inputs = pictures(&items, &NodeLook::default().inputs);
        assert_eq!(inputs[0].size().x, 82.0 + 40.5);
    }

    #[test]
    fn the_blocks_of_a_context_are_in_it() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 100.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        // No blocks yet: 25 of title, and the button in its box.
        assert_eq!(
            view.layout(context).unwrap().size.y,
            25.0 + 4.0 + 2.0 + 25.0 + 2.0 + 4.0
        );

        let blocks = [0, 1].map(|_| graph.insert_block(context, "Blend", None).unwrap());
        view.lay_out(&graph, &kit());
        let own = view.layout(context).unwrap();
        assert_eq!(own.size.x, 119.0 + 12.0);
        let offsets = blocks.map(|block| view.layout(block).unwrap().offset);
        assert_eq!(
            offsets,
            [Vec2::new(6.0, 31.0), Vec2::new(6.0, 31.0 + 53.0 + 1.0)]
        );
        let scene = view.scene(&graph);
        assert_eq!(scene.area(blocks[1]).unwrap().min, Vec2::new(106.0, 85.0));
        assert!(
            scene
                .area(context)
                .unwrap()
                .covers(scene.area(blocks[1]).unwrap())
        );

        // Only shown, there is nothing to add.
        view.read_only = true;
        view.lay_out(&graph, &kit());
        let parts = &view.layout(context).unwrap().parts;
        assert!(parts.iter().all(|(part, _)| *part != NodePart::AddBlock));
    }

    #[test]
    fn a_variable_a_constant_and_a_portal_are_one_row() {
        let mut graph = graph();
        let float = VariableCreationInfos::new("speed", TypeHandle::FLOAT, VariableKind::Input);
        let variable = graph.create_variable(float).unwrap();
        let reads = graph.create_variable_node(variable, Vec2::ZERO).unwrap();
        let constant = graph.create_constant_node(TypeHandle::COLOR, json!(-256), Vec2::ZERO);
        let constant = constant.unwrap();
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(reads).unwrap();
        // The stripe, the name and the port: 2 + 4 + 34 + 2 + 9 + 2.
        assert_eq!(layout.size, Vec2::new(53.0, 18.0));
        assert_eq!(layout.ports[0].center, Vec2::new(46.5, 9.0));
        assert_eq!(texts(&layout.items), ["speed"]);
        let layout = view.layout(constant).unwrap();
        let swatch = |item: &DrawItem| matches!(item, DrawItem::Fill { color: -256, .. });
        assert!(layout.items.iter().any(swatch));

        // One that is written has its port at the other side, and no stripe when it is the graph's own.
        graph.edit_variable(variable, |variable| {
            variable.modifiers = ModifierFlags::Write
        });
        view.lay_out(&graph, &kit());
        assert_eq!(view.layout(reads).unwrap().ports[0].center.x, 6.5);
        graph.edit_variable(variable, |variable| {
            variable.modifiers = ModifierFlags::None
        });
        view.lay_out(&graph, &kit());
        assert_eq!(view.layout(reads).unwrap().size.x, 49.0);
        // Without its variable it has no port.
        graph.delete_variables(&[variable]);
        view.lay_out(&graph, &kit());
        assert!(view.layout(reads).is_none(), "it went with it");
    }

    #[test]
    fn from_afar_a_node_is_two_boxes_and_then_one() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        graph.set_color(add, Some(0xFF11_2233_u32 as i32));
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let own = |view: &GraphView| {
            let grid = view.viewport.grid().len();
            view.draw_all(&graph, &kit()).split_off(grid)
        };
        view.viewport.set_scale(0.5);
        assert_eq!(view.viewport.lod(), GraphViewLod::Simplified);
        let body = DrawItem::Fill {
            area: area(0.0, 0.0, 59.5, 28.5),
            color: 0xFF38_3838_u32 as i32,
        };
        let title = DrawItem::Fill {
            area: area(0.0, 0.0, 59.5, 9.5),
            color: 0xFF11_2233_u32 as i32,
        };
        assert_eq!(own(&view), [body, title]);
        view.viewport.set_scale(0.2);
        assert_eq!(own(&view).len(), 1);
    }

    #[test]
    fn an_element_nobody_laid_out_is_left_to_the_host() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let mut view = view(&graph);
        view.measures = super::super::fixture::measure(&graph);
        let items = view.draw_all(&graph, &kit());
        assert!(matches!(items.last(), Some(DrawItem::Element { uid, .. }) if *uid == add));
    }

    #[test]
    fn a_text_too_long_for_its_field_is_cut() {
        let mut graph = graph();
        let text = node(&mut graph, "Text", 0.0, 0.0);
        graph.set_port_value(&input(text, "in"), &json!("a very long story\nwith lines"));
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let layout = view.layout(text).unwrap();
        // 55 wide, with 2 around: eight letters.
        assert!(
            texts(&layout.items).contains(&"a very l"),
            "{:?}",
            texts(&layout.items)
        );
        // A value that is a percentage is no translation that went wrong.
        graph.set_port_value(&input(text, "in"), &json!("50%"));
        view.lay_out(&graph, &kit());
        assert!(texts(&view.layout(text).unwrap().items).contains(&"50%"));
    }
}

mod edges {
    use super::*;

    #[test]
    fn the_line_around_a_node_says_what_it_is_now() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let around = |view: &GraphView| borders(&view.draw_all(&graph, &kit()));
        assert!(around(&view).is_empty());
        view.pointer_move(&graph, Vec2::new(60.0, 5.0), PLAIN);
        let own = area(0.0, 0.0, 119.0, 53.0);
        assert_eq!(around(&view), [(own, HOVERED)]);
        view.select(&graph, [first, second]);
        assert_eq!(
            around(&view),
            [
                (own, SELECTED),
                (own.moved(Vec2::new(300.0, 0.0)), SELECTED)
            ],
            "that it is selected says more"
        );
    }

    #[test]
    fn every_node_of_a_variable_shows_when_one_is_selected() {
        let mut graph = graph();
        let float = VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Local);
        let variable = graph.create_variable(float).unwrap();
        let mut make = |y| {
            graph
                .create_variable_node(variable, Vec2::new(0.0, y))
                .unwrap()
        };
        let (first, second) = (make(0.0), make(100.0));
        node(&mut graph, "Add", 0.0, 200.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        view.select(&graph, [first]);
        let colors: Vec<_> = borders(&view.draw_all(&graph, &kit()));
        let other = view.scene(&graph).area(second).unwrap();
        assert_eq!(colors.len(), 2);
        assert_eq!(colors[1], (other, HIGHLIGHTED));
    }

    #[test]
    fn a_context_is_pointed_at_beside_its_blocks() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 0.0, 0.0);
        graph.insert_block(context, "Blend", None).unwrap();
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let mut around = |x, y| {
            view.pointer_move(&graph, Vec2::new(x, y), PLAIN);
            borders(&view.draw_all(&graph, &kit()))
        };
        let whole = area(0.0, 0.0, 131.0, 25.0 + 4.0 + 2.0 + 53.0 + 25.0 + 6.0);
        assert_eq!(around(60.0, 10.0), [(whole, HOVERED)]);
        let inner = area(6.0, 31.0, 119.0, 53.0);
        assert_eq!(around(60.0, 35.0), [(inner, HOVERED)]);
        assert_eq!(around(5.0, 60.0), [], "between the two");
    }
}

mod pressing {
    use super::*;

    #[test]
    fn a_connector_is_in_front_of_its_node_and_can_be_selected_through_it() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let hit = |x, y| view.hit_test(&graph, Vec2::new(x, y));
        assert_eq!(hit(8.5, 26.0), Some(Hit::Port(input(add, "a"))));
        assert_eq!(
            hit(12.9, 30.4),
            Some(Hit::Port(input(add, "a"))),
            "its corner"
        );
        assert_eq!(hit(13.1, 26.0), Some(Hit::Element(add)));
        assert_eq!(hit(110.5, 26.0), Some(Hit::Port(output(add, "out"))));
        assert_eq!(hit(120.0, 26.0), None);
        // Over it is what it is called, and over the title what that is.
        view.pointer_move(&graph, Vec2::new(8.5, 26.0), PLAIN);
        assert_eq!(view.tooltips(&graph), Some(vec!["a (float)".to_owned()]));
        view.pointer_move(&graph, Vec2::new(10.0, 6.0), PLAIN);
        assert_eq!(view.tooltips(&graph), Some(vec!["Ports".to_owned()]));
        // Its right click selects the node.
        let port = Vec2::new(8.5, 26.0);
        assert!(view.pointer_down(&graph, port, 1, PLAIN));
        view.pointer_up(&mut graph, port, 1, PLAIN).unwrap();
        assert_eq!(view.selection(), [add]);
    }

    #[test]
    fn the_arrow_folds_a_node_and_undo_opens_it() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let is_folded = |graph: &GraphModel| graph.node(add).unwrap().settings.collapsed;
        press(&mut view, &mut graph, 111.0, 7.0);
        assert!(is_folded(&graph));
        assert_eq!(view.selection(), [add], "it is pressed as well");
        // It is where the node ends now.
        press(&mut view, &mut graph, 42.0, 7.0);
        assert!(!is_folded(&graph));
        assert!(view.undo(&mut graph) && is_folded(&graph));
        view.lay_out(&graph, &kit());
        // Pulled away, that was a drag.
        drag(&mut view, &mut graph, (42.0, 7.0), (142.0, 7.0));
        assert!(is_folded(&graph));
        assert_eq!(graph.position(add), Some(Vec2::new(100.0, 0.0)));
        // Looking is allowed where nothing else is.
        view.read_only = true;
        press(&mut view, &mut graph, 142.0, 7.0);
        assert!(!is_folded(&graph));
    }

    #[test]
    fn a_box_is_ticked_and_other_values_ask_for_an_editor() {
        let mut graph = rich_graph();
        let rich = node(&mut graph, "Rich", 0.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let middle = |view: &GraphView, wanted: &NodePart| {
            let parts = &view.layout(rich).unwrap().parts;
            let (_, area) = parts.iter().find(|(part, _)| part == wanted).unwrap();
            area.center()
        };
        let value = |port| NodePart::Value(ValuePlace::Port(port));
        let flag = graph.node(rich).unwrap().option_key("flag");
        let texts_now = |view: &GraphView| {
            let items = &view.layout(rich).unwrap().items;
            texts(items)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert!(texts_now(&view).contains(&"flag".to_owned()));
        assert!(
            !texts_now(&view).contains(&"speed".to_owned()),
            "in the inspector alone"
        );
        let at = middle(&view, &value(flag.clone()));
        press(&mut view, &mut graph, at.x, at.y);
        assert_eq!(graph.port_value(&flag), Some(json!(true)));
        assert!(
            texts_now(&view).contains(&"more".to_owned()),
            "it brought a port"
        );
        assert!(view.take_requests().is_empty());
        assert_eq!(view.history().undo_name(), Some("flag"));

        let place = ValuePlace::Port(input(rich, "in"));
        let at = middle(&view, &NodePart::Value(place.clone()));
        press(&mut view, &mut graph, at.x, at.y);
        assert_eq!(view.take_requests(), [Request::EditValue(place)]);
        assert!(view.undo(&mut graph));
        assert_eq!(graph.port_value(&flag), Some(json!(false)));

        view.read_only = true;
        view.lay_out(&graph, &kit());
        let parts = &view.layout(rich).unwrap().parts;
        let is_value = |(part, _): &(NodePart, Area)| matches!(part, NodePart::Value(_));
        assert!(!parts.iter().any(is_value));
    }

    #[test]
    fn a_block_goes_where_it_is_dropped() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 0.0, 0.0);
        let [a, b, c] = [0, 1, 2].map(|_| graph.insert_block(context, "Blend", None).unwrap());
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let order = |graph: &GraphModel| graph.node(context).unwrap().kind.blocks().to_vec();
        // They start at 31, 85 and 139, and each is 53 high.
        let grip = |row: f32| (60.0, 36.0 + row * 54.0);
        drag(&mut view, &mut graph, grip(0.0), (60.0, 130.0));
        assert_eq!(order(&graph), [b, a, c], "below the middle of the second");
        drag(&mut view, &mut graph, grip(2.0), (60.0, 33.0));
        assert_eq!(order(&graph), [c, b, a]);
        assert!(view.undo(&mut graph));
        assert_eq!(order(&graph), [b, a, c]);
        for to in [(60.0, 50.0), (60.0, 90.0), (400.0, 90.0), (60.0, 10.0)] {
            drag(&mut view, &mut graph, grip(0.0), to);
            assert_eq!(
                order(&graph),
                [b, a, c],
                "{to:?} is where it is, or nowhere"
            );
        }

        // While it is dragged, a line shows where it would go.
        let line = |view: &GraphView| match view.draw_all(&graph, &kit()).pop() {
            Some(DrawItem::Fill { area, color }) if color == 0x88FF_FFFF_u32 as i32 => Some(area),
            _ => None,
        };
        view.pointer_down(&graph, Vec2::from(grip(0.0)), 0, PLAIN);
        assert_eq!(line(&view), None);
        view.pointer_move(&graph, Vec2::new(60.0, 190.0), PLAIN);
        assert_eq!(line(&view), Some(area(6.0, 192.0, 119.0, 1.0)));
        view.cancel();

        let add = view.layout(context).unwrap().parts.clone();
        let (_, button) = add
            .iter()
            .find(|(part, _)| *part == NodePart::AddBlock)
            .unwrap();
        let at = button.center();
        press(&mut view, &mut graph, at.x, at.y);
        assert_eq!(view.take_requests(), [Request::BlockLibrary(context)]);
    }

    #[test]
    fn a_double_click_on_a_title_asks_for_a_name() {
        let mut graph = graph();
        node(&mut graph, "Add", 0.0, 0.0);
        let mat = graph.create_placemat("Mat", Vec2::new(0.0, 200.0), Vec2::new(200.0, 100.0));
        let subgraph = graph.create_local_subgraph(None).unwrap();
        let target = crate::nodegraph::SubgraphTarget::Local(graph.add_local_subgraph(subgraph));
        let inner = graph
            .create_subgraph_node(target, "Inner", Vec2::new(300.0, 0.0))
            .unwrap();
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let mut twice = |x, y| {
            press(&mut view, &mut graph, x, y);
            press(&mut view, &mut graph, x, y);
            let is_done = view.double_click(&mut graph, Vec2::new(x, y), 0);
            (is_done.unwrap(), view.take_requests())
        };
        assert_eq!(twice(100.0, 215.0), (true, vec![Request::Rename(mat)]));
        assert_eq!(twice(306.0, 7.0), (true, vec![Request::Rename(inner)]));
        assert_eq!(
            twice(302.0, 1.0),
            (true, vec![Request::Enter(inner)]),
            "beside it"
        );
        assert_eq!(
            twice(10.0, 7.0),
            (false, vec![]),
            "a class has its own name"
        );
    }

    #[test]
    fn a_variable_is_dropped_on_the_canvas_or_on_a_port() {
        let mut graph = graph();
        let add = node(&mut graph, "Add", 200.0, 0.0);
        let mut new = |name: &str, data_type, kind| {
            let infos = VariableCreationInfos::new(name, data_type, kind);
            graph.create_variable(infos).unwrap()
        };
        let own = new("own", TypeHandle::FLOAT, VariableKind::Local);
        let text = new("text", TypeHandle::STRING, VariableKind::Local);
        let result = new("result", TypeHandle::FLOAT, VariableKind::Output);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let port = Vec2::new(208.5, 26.0);
        let out = Vec2::new(310.5, 26.0);
        let mut wires = |variable, at| {
            view.drop_variable(&mut graph, variable, at).unwrap();
            view.lay_out(&graph, &kit());
            graph.wires().count()
        };
        assert_eq!(wires(own, Vec2::new(10.0, 300.0)), 0);
        assert_eq!(wires(own, port), 1);
        assert_eq!(wires(text, Vec2::new(208.5, 42.0)), 1, "of another type");
        assert_eq!(wires(result, out), 2, "it takes what the node gives");
        assert!(graph.is_connected(&input(add, "a")) && graph.is_connected(&output(add, "out")));
        let outside = view.drop_variable(&mut graph, own, Vec2::splat(-5.0));
        assert!(outside.is_err());
        assert!(
            view.drop_variable(&mut graph, Uuid::new_v4(), port)
                .is_err()
        );
    }
}

mod previews {
    use super::*;

    fn rich(view: &GraphView, graph: &GraphModel) -> f32 {
        let node = graph.nodes().next().unwrap().uid;
        view.layout(node).unwrap().size.y
    }

    #[test]
    fn a_preview_is_drawn_in_the_node_and_folds_away() {
        let mut graph = rich_graph();
        let node = node(&mut graph, "Rich", 100.0, 0.0);
        let mut view = view(&graph);
        view.lay_out(&graph, &kit());
        let empty = rich(&view, &graph);
        graph.set_port_value(&input(node, "in"), &json!(7.0));
        view.previews = Some(Rc::new(|context| {
            assert_eq!(context.option("flag"), Some(json!(false)));
            let value = context.value("in").and_then(|value| value.as_f64());
            Ok(NodePreview {
                height: 30.0,
                items: vec![DrawItem::Fill {
                    area: Area::new(Vec2::ZERO, Vec2::new(context.width, 30.0)),
                    color: value.unwrap_or_default() as i32,
                }],
            })
        }));
        view.lay_out(&graph, &kit());
        assert_eq!(rich(&view, &graph), empty + 30.0);
        let shown = |view: &GraphView, graph: &GraphModel| {
            let mut items = view.draw_all(graph, &kit()).into_iter();
            items.find_map(|item| match item {
                DrawItem::Fill { area, color: 7 } => Some(area),
                _ => None,
            })
        };
        let layout = view.layout(node).unwrap();
        let top = layout.size.y - 2.0 - 8.0 - 2.0 - 30.0;
        assert_eq!(
            shown(&view, &graph),
            Some(area(102.0, top, layout.size.x - 4.0, 30.0))
        );

        let arrow = (100.0 + layout.size.x / 2.0, layout.size.y - 6.0);
        press(&mut view, &mut graph, arrow.0, arrow.1);
        assert!(!graph.node(node).unwrap().settings.preview_expanded);
        assert_eq!(shown(&view, &graph), None);
        assert_eq!(rich(&view, &graph), empty - 2.0, "only the arrow is left");
        assert!(view.undo(&mut graph));
        view.lay_out(&graph, &kit());
        assert!(shown(&view, &graph).is_some());
        // Of a node that is folded there is none to be asked for.
        graph.edit_node(node, |node| node.collapsed = true);
        view.previews = Some(Rc::new(|_| panic!("nobody sees it")));
        view.lay_out(&graph, &kit());
        assert_eq!(rich(&view, &graph), 15.0);
    }

    #[test]
    fn a_preview_that_fails_says_so_and_the_node_is_fine() {
        let mut graph = rich_graph();
        node(&mut graph, "Rich", 0.0, 0.0);
        let add = node(&mut graph, "Add", 300.0, 0.0);
        let mut view = view(&graph);
        view.previews = Some(Rc::new(|_| Err("no lamp".to_owned())));
        view.lay_out(&graph, &kit());
        let items = view.draw_all(&graph, &kit());
        let told = items.iter().find_map(|item| match item {
            DrawItem::Text { text, color, .. } if text == "no lamp" => Some(*color),
            _ => None,
        });
        assert_eq!(told, Some(0xFFFF_5555_u32 as i32));
        assert!(texts(&items).contains(&"flag") && view.layout(add).is_some());
        for height in [f32::NAN, f32::INFINITY, -5.0] {
            view.previews = Some(Rc::new(move |_| {
                Ok(NodePreview {
                    height,
                    items: Vec::new(),
                })
            }));
            view.lay_out(&graph, &kit());
            assert!(rich(&view, &graph).is_finite(), "{height}");
            assert!(rich(&view, &graph) > 0.0);
        }
    }

    #[test]
    fn a_preview_leaves_to_the_host_what_takes_a_device() {
        let mut graph = rich_graph();
        let node = node(&mut graph, "Rich", 0.0, 0.0);
        let mut view = view(&graph);
        view.previews = Some(Rc::new(|context| {
            Ok(NodePreview {
                height: 20.0,
                items: vec![DrawItem::Element {
                    uid: context.node,
                    area: Area::new(Vec2::ZERO, Vec2::splat(20.0)),
                    scale: 1.0,
                    lod: GraphViewLod::Full,
                    is_selected: false,
                    is_hovered: false,
                }],
            })
        }));
        view.lay_out(&graph, &kit());
        view.viewport.set_scale(2.0);
        let left = view
            .draw_all(&graph, &kit())
            .into_iter()
            .find_map(|item| match item {
                DrawItem::Element {
                    uid, area, scale, ..
                } => Some((uid, area.size(), scale)),
                _ => None,
            });
        assert_eq!(left, Some((node, Vec2::splat(40.0), 2.0)));
    }
}

mod paper {
    use super::*;

    #[test]
    fn an_edge_of_a_placemat_is_pulled() {
        let mut graph = graph();
        let mat = graph.create_placemat("Mat", Vec2::new(10.0, 10.0), Vec2::new(200.0, 150.0));
        let mut view = view(&graph);
        let now = |view: &GraphView, graph: &GraphModel| view.scene(graph).area(mat).unwrap();
        // While it is pulled the graph does not know.
        view.pointer_down(&graph, Vec2::new(208.0, 158.0), 0, PLAIN);
        view.pointer_move(&graph, Vec2::new(258.0, 178.0), PLAIN);
        assert_eq!(now(&view, &graph), area(10.0, 10.0, 250.0, 170.0));
        let items = view.draw_all(&graph, &kit());
        let mats = items.iter().filter_map(|item| match item {
            DrawItem::Fill { area, color } if *color == 0x9060_6AEE_u32 as i32 => Some(*area),
            _ => None,
        });
        assert_eq!(mats.collect::<Vec<_>>(), [area(10.0, 10.0, 250.0, 170.0)]);
        assert!(view.selection().is_empty(), "nor is it selected");
        view.pointer_up(&mut graph, Vec2::new(258.0, 178.0), 0, PLAIN)
            .unwrap();
        assert_eq!(
            graph.placemats().next().unwrap().size,
            Vec2::new(250.0, 170.0)
        );
        assert!(view.undo(&mut graph));
        assert_eq!(now(&view, &graph), area(10.0, 10.0, 200.0, 150.0));

        // Up left, no smaller than it can be, and the other corner stays.
        drag(&mut view, &mut graph, (12.0, 12.0), (400.0, 400.0));
        assert_eq!(now(&view, &graph), area(90.0, 100.0, 120.0, 60.0));
        // A press alone is nothing to undo.
        let before = view.history().undo_name().map(str::to_owned);
        assert!(view.undo(&mut graph));
        drag(&mut view, &mut graph, (12.0, 12.0), (12.0, 12.0));
        assert_eq!(before.as_deref(), Some("graph.commands.resize"));
        assert!(!view.undo(&mut graph));
    }

    #[test]
    fn a_placemat_that_is_too_small_is_so_until_it_is_pulled() {
        let mut graph = graph();
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::new(50.0, 40.0));
        let mut view = view(&graph);
        drag(&mut view, &mut graph, (49.0, 35.0), (49.0, 35.0));
        assert_eq!(view.scene(&graph).area(mat).unwrap().max.x, 50.0);
        assert!(!view.undo(&mut graph));
        drag(&mut view, &mut graph, (49.0, 35.0), (59.0, 35.0));
        assert_eq!(view.scene(&graph).area(mat).unwrap().max.x, 120.0);
    }

    #[test]
    fn only_the_edge_that_is_pulled_goes_onto_the_grid() {
        let mut graph = graph();
        let mat = graph.create_placemat("Mat", Vec2::new(3.0, 3.0), Vec2::new(200.0, 150.0));
        let mut view = view(&graph);
        view.preferences.snap_to_grid = true;
        let grid = view.preferences.grid().unwrap();
        drag(&mut view, &mut graph, (201.0, 100.0), (247.0, 100.0));
        let area = view.scene(&graph).area(mat).unwrap();
        assert_eq!((area.min, area.max.y), (Vec2::splat(3.0), 153.0));
        assert_eq!(area.max.x % grid, 0.0);
    }

    #[test]
    fn inside_a_placemat_is_canvas_and_its_edge_is_not_in_a_graph_that_is_shown() {
        let mut graph = graph();
        graph.create_placemat("Mat", Vec2::ZERO, Vec2::new(200.0, 150.0));
        let mut view = view(&graph);
        view.pointer_down(&graph, Vec2::new(100.0, 100.0), 0, PLAIN);
        view.pointer_move(&graph, Vec2::new(120.0, 120.0), PLAIN);
        assert!(view.region().is_some());
        view.cancel();
        view.read_only = true;
        view.pointer_down(&graph, Vec2::new(199.0, 100.0), 0, PLAIN);
        view.pointer_move(&graph, Vec2::new(300.0, 100.0), PLAIN);
        assert!(view.region().is_some(), "that is canvas, too");
    }

    #[test]
    fn a_note_folds_and_its_text_asks_for_an_editor() {
        let mut graph = graph();
        let note = graph.create_sticky_note(Vec2::new(50.0, 50.0));
        graph.edit_sticky_note(note, |note| note.content = "remember".into());
        let mut view = view(&graph);
        let size =
            |view: &GraphView, graph: &GraphModel| view.scene(graph).area(note).unwrap().size();
        assert_eq!(size(&view, &graph), Vec2::new(150.0, 100.0));
        assert!(texts(&view.draw_all(&graph, &kit())).contains(&"remember"));
        press(&mut view, &mut graph, 100.0, 100.0);
        let place = ValuePlace::Note(note);
        assert_eq!(view.take_requests(), [Request::EditValue(place.clone())]);
        view.write_value(&mut graph, &place, &json!(["two", "lines"]))
            .unwrap();
        assert_eq!(place.read(&graph), Some(json!(["two", "lines"])));
        assert_eq!(graph.sticky_notes().next().unwrap().content, "two\nlines");

        press(&mut view, &mut graph, 56.0, 57.0);
        assert_eq!(size(&view, &graph), Vec2::new(150.0, 14.0));
        assert!(!texts(&view.draw_all(&graph, &kit())).contains(&"two"));
        assert_eq!(view.hit_test(&graph, Vec2::new(100.0, 100.0)), None);
        assert!(view.undo(&mut graph));
        assert_eq!(size(&view, &graph).y, 100.0);
    }

    #[test]
    fn a_placemat_and_a_note_are_drawn_with_the_zoom() {
        let mut graph = graph();
        graph.create_placemat("Mat", Vec2::new(10.0, 10.0), Vec2::new(200.0, 150.0));
        let mut view = view(&graph);
        view.viewport.set_scale(2.0);
        let items = view.draw_all(&graph, &kit());
        let title = items.iter().find_map(|item| match item {
            DrawItem::Text { position, size, .. } => Some((*position, *size)),
            _ => None,
        });
        // 5 in, half of what is left of 190 beside 36, and 8 down.
        assert_eq!(title, Some((Vec2::new((10.0 + 82.0) * 2.0, 36.0), 36.0)));
    }
}
