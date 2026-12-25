//! `SubgraphRegistry` — who has to know that a graph was saved.
//!
//! It has a graph's name for nothing but to pass it on. A graph that shows another has copied its ports, and
//! when that is saved with others, whoever has the first one open has to define those nodes again. So it is a
//! list of listeners, and not an [`LDLRegistry`](crate::registry::LDLRegistry), which finds something by its
//! name: that is what [`GraphLibrary`](super::resource::GraphLibrary) has one for.
//!
//! In Java it is one for the whole game and holds what registers. Here it is a value. A clone is the same
//! registry, and everything that opens graphs should have one of the same, whatever editor it is in.
//!
//! **Deviation.** `notifyExternalGraphSaved` catches what a listener throws, so that the others still hear of
//! it. Nothing here throws, and a listener that panics is a bug to be seen.

use std::cell::RefCell;
use std::rc::Rc;

use crate::gui::sync::value::Hooks;
use crate::nodegraph::graph::GraphModel;
use crate::syncdata::Subscription;

/// `SubgraphRegistry`, see [the module](self).
#[derive(Clone, Default)]
pub struct SubgraphRegistry(Hooks<String>);

impl SubgraphRegistry {
    /// `registerListener` — calls `listener` with the path of every graph that is saved. Unsubscribing is
    /// `unregisterListener`, and dropping the subscription is not.
    pub fn on_saved(&self, listener: impl Fn(&str) + 'static) -> Subscription {
        self.0.add(move |path| listener(path))
    }

    /// `register(GraphModel)` — for a graph that is open without a view. The nodes in it that show a graph
    /// which is saved [follow](GraphModel::redefine_subgraph_nodes_at). It is not held, and one that somebody is
    /// in the middle of changing is passed over.
    pub fn register(&self, graph: &Rc<RefCell<GraphModel>>) -> Subscription {
        let graph = Rc::downgrade(graph);
        self.on_saved(move |path| {
            if let Some(graph) = graph.upgrade()
                && let Ok(mut graph) = graph.try_borrow_mut()
            {
                graph.redefine_subgraph_nodes_at(path);
            }
        })
    }

    /// `notifyExternalGraphSaved` — the graph at `path` was saved. Whoever saves one other than in an editor for
    /// graphs says so here. A listener may add and remove others.
    pub fn notify_saved(&self, path: &str) {
        self.0.call(&path.to_owned());
    }
}
