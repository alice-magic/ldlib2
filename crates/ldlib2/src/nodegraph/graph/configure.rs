//! `IFieldConstantConfigurable` — the rows that edit the values written into a graph.
//!
//! Java gives ports, constant nodes and variables the interface, and each builds one row. A row here
//! is a [`Binding`] to the graph, and the accessor for the value's type makes it what it is, so a
//! number has its range and a vector its parts without anything about them in this module.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;
use uuid::Uuid;

use super::GraphModel;
use crate::configurator::core::{
    Binding, Configurable, Configurator, ConfiguratorGroup, ConfiguratorKind, IConfigurable,
};
use crate::nodegraph::node::NodeKind;
use crate::nodegraph::port::{PortDirection, PortKey, PortModel, PortOrientation};
use crate::nodegraph::types::{Constant, TypeHandle, TypeHandles};

/// A node or a variable, as something the configurator can edit. Anything else has no rows.
///
/// - A node has its options that are shown in the inspector, and then the inputs that hold a value of
///   their own. An input a wire leads to is not among them, unless
///   [`hide_connected_ports_editor`](super::Graph::hide_connected_ports_editor) says otherwise.
/// - A constant node has its value.
/// - A variable has the value it starts with.
#[derive(Clone)]
pub struct ElementConfigurator {
    /// The graph, which the rows go on using.
    pub graph: Rc<RefCell<GraphModel>>,
    /// The uid of the node or variable.
    pub element: Uuid,
}

/// Where a value is.
#[derive(Clone)]
enum Place {
    Port(PortKey),
    Constant(Uuid),
    Variable(Uuid),
}

/// What a row needs, taken out of the graph so that it is not borrowed while the row is built.
struct Row {
    place: Place,
    field: String,
    title: String,
    data_type: TypeHandle,
    configurable: Configurable,
}

impl GraphModel {
    fn configurator_rows(&self, uid: Uuid) -> Vec<Row> {
        if let Some(variable) = self.variable(uid) {
            let initial = variable.initialization.as_ref();
            let row = |held| self.constant_row(Place::Variable(uid), &variable.name, held);
            return initial.map(row).into_iter().collect();
        }
        let Some(node) = self.node(uid) else {
            return Vec::new();
        };
        if let NodeKind::Constant(held) = &node.kind {
            let title = self.graph.types().friendly_name(&held.type_handle);
            return vec![self.constant_row(Place::Constant(uid), title, held)];
        }
        let options = node.options().iter();
        let options = options.filter(|option| option.visibility.show_in_inspector());
        let options = options.map(|option| &option.port);
        let inputs = self.visible_ports(uid, PortDirection::Input).into_iter();
        let inputs = inputs.filter(|port| {
            let connected = self.is_connected(&port.key);
            let vertical = port.orientation == PortOrientation::Vertical;
            !(connected && self.graph.hide_connected_ports_editor())
                && (!vertical || self.graph.show_vertical_port_configurator())
        });
        let row = |port: &PortModel| {
            self.port_value(&port.key)?;
            Some(Row {
                place: Place::Port(port.key.clone()),
                field: port.key.name.clone(),
                title: port.title().to_string(),
                data_type: port.data_type.clone(),
                configurable: port.configurable.clone()?,
            })
        };
        options.chain(inputs).filter_map(row).collect()
    }

    fn constant_row(&self, place: Place, title: &str, held: &Constant) -> Row {
        let info = self.graph.types().get(&held.type_handle);
        Row {
            place,
            field: "value".into(),
            title: title.into(),
            data_type: held.type_handle.clone(),
            configurable: info.map(|i| i.configurable.clone()).unwrap_or_default(),
        }
    }

    fn value_at(&self, place: &Place) -> Option<Value> {
        match place {
            Place::Port(key) => self.port_value(key),
            Place::Constant(node) => match &self.node(*node)?.kind {
                NodeKind::Constant(constant) => Some(constant.value.clone()),
                _ => None,
            },
            Place::Variable(uid) => {
                let initial = self.variable(*uid)?.initialization.as_ref();
                initial.map(|constant| constant.value.clone())
            }
        }
    }

    fn set_value_at(&mut self, place: &Place, value: &Value) -> bool {
        match place {
            Place::Port(key) => self.set_port_value(key, value),
            Place::Constant(node) => self.set_constant_value(*node, value),
            Place::Variable(uid) => self.set_variable_value(*uid, value),
        }
    }
}

impl IConfigurable for ElementConfigurator {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let rows = self.graph.borrow().configurator_rows(self.element);
        for row in rows {
            let binding = bind(&self.graph, &row.place);
            let name = row.configurable.label(&row.title);
            // Not borrowed from here on: an accessor may write to the row it is making.
            let graph = self.graph.borrow().graph.clone();
            let configurator = value_row(
                graph.types(),
                &row.data_type,
                &name,
                binding,
                &row.configurable,
            );
            father.add(Configurator {
                tips: row.configurable.tips,
                source_field: Some(row.field),
                ..configurator
            });
        }
    }

    fn configurable_name(&self) -> String {
        let graph = self.graph.borrow();
        let variable = graph.variable(self.element).map(|v| v.name.clone());
        let name = variable.or_else(|| graph.title(self.element));
        name.unwrap_or_default()
    }
}

/// The row for a value of `data_type`, by the accessor there is for that. Blank without one.
pub(in crate::nodegraph) fn value_row(
    types: &TypeHandles,
    data_type: &TypeHandle,
    name: &str,
    binding: Binding,
    configurable: &Configurable,
) -> Configurator {
    let info = types.get(data_type);
    let accessor = info.and_then(|info| types.editors().find_by_type(&info.desc));
    match accessor {
        Some(accessor) => accessor.create(name, binding, configurable),
        None => Configurator::new(name, ConfiguratorKind::Blank),
    }
}

/// `getValue` and `setValue` of a constant, for a widget to keep.
fn bind(graph: &Rc<RefCell<GraphModel>>, place: &Place) -> Binding {
    let (source, target) = (Rc::clone(graph), Rc::clone(graph));
    let (from, to) = (place.clone(), place.clone());
    Binding::new(
        move || source.borrow().value_at(&from).unwrap_or(Value::Null),
        move |value| {
            // A value that is refused is one the row does not show either.
            target.borrow_mut().set_value_at(&to, &value);
        },
    )
}
