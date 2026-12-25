//! The canvas as an element: what the constructor of `GraphView` wires together, and `GraphBreadcrumb`.
//!
//! [`GraphCanvas`] is a [`Widget`] around a [`GraphView`]. It hands on what the pointer and the keyboard
//! do, in the space the element is laid out in, and reads the zoom limits and the colours of the grid
//! from the stylesheet. All of the behaviour is in the view.
//!
//! # Where the graph comes from
//!
//! The canvas is made with a function that lends it the graph for a moment. For a graph that is by itself
//! that is `move |run| run(&mut graph.borrow_mut())`. For one inside of another it goes down there with
//! [`edit_local_subgraph`](GraphModel::edit_local_subgraph), and the nodes around that show it follow by
//! themselves. The function is only called in here, from an event or [`GraphCanvas::with`].
//!
//! # What is told to whom
//!
//! What is selected is the [value](Bindable) of the canvas, so that an inspector can listen for it. What
//! it wants done is a [`Request`], for [`GraphCanvas::on_request`]. Both are told of when the canvas and
//! the graph are free again, so a listener may use either.
//!
//! # What is not here
//!
//! `FieldValueInspector` is a label next to the rows of a
//! [`ConfiguratorGroup`](crate::configurator::core::ConfiguratorGroup), each hidden when it is empty, and
//! `GraphInspector` is an inspector with a title. The rows are in [`inspect`](super::inspect), and an
//! [`Inspector`](crate::gui::ui::elements::inspector::Inspector) shows them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Request};
use super::command::CommandError;
use super::draw::{DrawItem, paint};
use super::viewport::ViewportStyle;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::library::LibraryLook;
use crate::gui::ui::elements::{Bindable, Bound, Toolkit};
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::widget::{
    Drag, EventKind, Plain, StyleGroup, UIElement, UIEvent, WeakUIElement, Widget,
};
use crate::nodegraph::graph::GraphModel;

/// Told of what the canvas wants.
type RequestListener = Rc<dyn Fn(&Request)>;

/// A method that an event calls.
type Handler = fn(&GraphCanvas, &mut UIEvent);

/// Lends the graph to whatever it is called with.
type GraphSource = Box<dyn Fn(&mut dyn FnMut(&mut GraphModel))>;

/// `event.dragHandler.draggingObject` — the canvas is what is dragged, and knows what for.
struct Held;

/// The canvas, see [the module](self).
pub struct GraphCanvas {
    kit: Toolkit,
    source: GraphSource,
    view: RefCell<GraphView>,
    selection: Bound<Vec<Uuid>>,
    listeners: RefCell<Vec<RequestListener>>,
    own: RefCell<WeakUIElement>,
    /// Whether the style may be another than the view has.
    is_restyled: Cell<bool>,
    /// Whether the nodes are laid out here.
    has_nodes: bool,
    /// `itemLibrary`, as far as it outlives its window.
    pub(super) library_look: Rc<LibraryLook>,
}

impl GraphCanvas {
    /// `new GraphView().loadGraph(graph)`. `source` calls what it is given with the graph `view` is of.
    pub fn new(
        kit: &Toolkit,
        view: GraphView,
        source: impl Fn(&mut dyn FnMut(&mut GraphModel)) + 'static,
    ) -> Self {
        Self {
            kit: kit.clone(),
            source: Box::new(source),
            selection: Bound::new(view.selection().to_vec()),
            view: RefCell::new(view),
            listeners: RefCell::default(),
            own: RefCell::default(),
            is_restyled: Cell::new(true),
            has_nodes: false,
            library_look: Rc::default(),
        }
    }

    /// `createElementUI` — the same canvas, that lays its nodes out and draws them. Without this somebody else
    /// does, and says how large they are in [`GraphView::measures`].
    pub fn with_nodes(self) -> Self {
        Self {
            has_nodes: true,
            ..self
        }
    }

    /// Does something with the view and its graph, and tells whoever listens what came of it. `None` when
    /// that is being done already, or there is no graph.
    pub fn with<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> Option<R> {
        let result = self.lend(run);
        self.tell(true);
        result
    }

    fn lend<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> Option<R> {
        // Asked first: whoever is in the view has the graph as well, and `source` would find it taken.
        drop(self.view.try_borrow_mut().ok()?);
        let (mut run, mut result) = (Some(run), None);
        (self.source)(&mut |graph| {
            let Ok(mut view) = self.view.try_borrow_mut() else {
                return;
            };
            if let Some(run) = run.take() {
                result = Some(run(&mut view, graph));
            }
        });
        result
    }

    /// The same, for something the graph may refuse.
    pub(super) fn attempt<R>(
        &self,
        run: impl FnOnce(&mut GraphView, &mut GraphModel) -> Result<R, CommandError>,
    ) -> Option<R> {
        self.with(|view, graph| match run(view, graph) {
            Ok(done) => Some(done),
            Err(error) => {
                view.request(Request::Refused(error));
                None
            }
        })
        .flatten()
    }

    /// Tells of another selection, unless `of_selection` is unset, and of what the canvas wants. Without a
    /// listener for that it is kept, for [`GraphView::take_requests`].
    fn tell(&self, of_selection: bool) {
        let Ok(mut view) = self.view.try_borrow_mut() else {
            return;
        };
        let is_new = self.selection.replace(view.selection().to_vec());
        let listeners = self.listeners.borrow().clone();
        let requests = if listeners.is_empty() {
            Vec::new()
        } else {
            view.take_requests()
        };
        drop(view);
        if is_new && of_selection {
            self.selection.notify();
        }
        for request in &requests {
            listeners.iter().for_each(|listener| listener(request));
        }
    }

    /// Calls `listener` with everything the canvas wants from now on.
    pub fn on_request(&self, listener: impl Fn(&Request) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(listener));
    }

    /// `drawContents` — draws all of it where the pose of `context` has the element. `element` draws whatever
    /// is still a [`DrawItem::Element`]: nodes, unless they are laid out here, and what a preview leaves to it.
    pub fn draw<'a>(
        &self,
        context: &mut GuiContext<'a>,
        element: &mut dyn FnMut(&mut GuiContext<'a>, &DrawItem),
    ) {
        let items = self.with(|view, graph| match self.has_nodes {
            true => view.draw_all(graph, &self.kit),
            false => view.draw(graph),
        });
        paint(context, &items.unwrap_or_default(), element);
    }

    /// `screenTick` — follows the layout and the style, and shows all of the graph once it can.
    fn follow(&self) {
        let Some(own) = self.own.borrow().upgrade() else {
            return;
        };
        let area = Area::new(own.content_position(), own.content_size());
        let style = self.is_restyled.take().then(|| ViewportStyle::of(&own));
        let gui_scale = self.kit.game.gui_scale();
        self.with(|view, graph| {
            view.viewport.style = style.unwrap_or(view.viewport.style);
            view.viewport.gui_scale = gui_scale;
            if self.has_nodes {
                view.lay_out(graph, &self.kit);
            }
            view.set_area(graph, area);
        });
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        let own = event.current.clone();
        let is_dragging = own.ui().is_some_and(|ui| ui.is_dragging());
        let (at, button) = (own.to_local(event.position), event.button);
        let is_held = self.with(|view, graph| {
            if !is_dragging {
                // The end of the last one was not told, or this would not be another.
                view.cancel();
            }
            view.pointer_down(graph, at, button, event.modifiers)
        });
        if is_held == Some(true) {
            own.focus();
            let is_moving = self.view.try_borrow().is_ok_and(|view| view.is_moving());
            let icon = is_moving.then(|| Texture::parse("icon(move)")).flatten();
            let drag = Drag::new(Held, icon.unwrap_or_default());
            own.start_drag(drag.sized(Vec2::splat(12.0)));
            event.stop_propagation();
        }
    }

    fn on_mouse_move(&self, event: &mut UIEvent) {
        let at = event.current.to_local(event.position);
        self.with(|view, graph| {
            // A drag is told of by itself, and also where this is not.
            if event.kind == EventKind::DragSourceUpdate || view.held_button().is_none() {
                view.pointer_move(graph, at, event.modifiers);
            }
        });
    }

    fn on_drag_end(&self, event: &mut UIEvent) {
        let is_own = event.drag.as_ref().and_then(Drag::object::<Held>).is_some();
        if !is_own {
            return;
        }
        let at = event.current.to_local(event.position);
        self.attempt(|view, graph| match view.held_button() {
            Some(button) => view.pointer_up(graph, at, button, event.modifiers),
            None => Ok(()),
        });
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        let (at, steps) = (event.current.to_local(event.position), event.delta.y);
        if self.with(|view, _| view.wheel(at, steps)) == Some(true) {
            event.stop_propagation();
        }
    }

    fn on_double_click(&self, event: &mut UIEvent) {
        let (at, button) = (event.current.to_local(event.position), event.button);
        if self.attempt(|view, graph| view.double_click(graph, at, button)) == Some(true) {
            event.stop_propagation();
        }
    }

    fn on_tooltips(&self, event: &mut UIEvent) {
        let tooltips = self.lend(|view, graph| view.tooltips(graph)).flatten();
        event.tooltips = tooltips.or(event.tooltips.take());
    }

    fn on_key_down(&self, event: &mut UIEvent) {
        let key = event.key_code;
        if self.attempt(|view, graph| view.key_down(graph, key)) == Some(true) {
            event.stop_propagation();
        }
    }

    fn claims(&self, command: &str) -> bool {
        let view = self.view.try_borrow();
        view.is_ok_and(|view| view.claims(command))
    }

    fn on_validate_command(&self, event: &mut UIEvent) {
        let command = event.command.as_deref().unwrap_or_default();
        if self.claims(command) {
            event.stop_propagation();
        }
    }

    fn on_execute_command(&self, event: &mut UIEvent) {
        let command = event.command.clone().unwrap_or_default();
        if !self.claims(&command) {
            return;
        }
        event.stop_propagation();
        let game = Rc::clone(&self.kit.game);
        self.attempt(|view, graph| view.execute(graph, &command, &*game));
    }
}

/// `GraphView.GraphViewStyle`.
const STYLE: &[StyleGroup] = &[(
    "GraphViewStyle",
    &[
        P::ALLOW_ZOOM,
        P::ALLOW_PAN,
        P::MIN_SCALE,
        P::MAX_SCALE,
        P::GRID_SIZE,
        P::GRID_MIN_PIXELS,
        P::GRID_SUBDIVISIONS,
        P::GRID_LINE_WIDTH,
        P::GRID_LINE_COLOR,
        P::GRID_ACCENT_COLOR,
        P::LOD_ENABLED,
        P::LOD_SIMPLIFIED_PIXEL_SCALE,
        P::LOD_BLOCK_PIXEL_SCALE,
    ],
)];

impl Widget for GraphCanvas {
    fn element_name(&self) -> &str {
        "node-graph-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.replace(element.downgrade());
        element.add_class("__node-graph-view__");
        element.set_focusable(true);
        element.style().set_overflow_visible(false);
        element.style().set(P::MAX_SCALE, 2.0_f32);
        let listeners: [(EventKind, Handler); 14] = [
            (EventKind::MouseDown, Self::on_mouse_down),
            (EventKind::MouseMove, Self::on_mouse_move),
            (EventKind::DragSourceUpdate, Self::on_mouse_move),
            (EventKind::DragEnd, Self::on_drag_end),
            (EventKind::MouseWheel, Self::on_wheel),
            (EventKind::DoubleClick, Self::on_double_click),
            (EventKind::KeyDown, Self::on_key_down),
            (EventKind::HoverTooltips, Self::on_tooltips),
            (EventKind::ValidateCommand, Self::on_validate_command),
            (EventKind::ExecuteCommand, Self::on_execute_command),
            (EventKind::LayoutChanged, |own, _| own.follow()),
            (EventKind::Tick, |own, _| own.follow()),
            (EventKind::StyleChanged, |own, _| own.is_restyled.set(true)),
            (EventKind::MouseLeave, |own, _| {
                own.with(|view, _| view.pointer_left());
            }),
        ];
        for (kind, listener) in listeners {
            element.on(kind, move |event| {
                let own = event.current.clone();
                if let Some(canvas) = own.widget::<Self>() {
                    listener(canvas, event);
                }
            });
        }
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        STYLE
    }
}

/// `getSelected`.
impl Bindable for GraphCanvas {
    type Value = Vec<Uuid>;

    fn bound(&self) -> &Bound<Vec<Uuid>> {
        &self.selection
    }

    fn set_value(&self, value: Vec<Uuid>, notify: bool) {
        self.lend(|view, graph| view.select(graph, value));
        self.tell(notify);
    }
}

/// `GraphBreadcrumb` — the way down to the graph that is shown, by the names of the graphs on it. A click
/// on any but the last calls `on_jump` with how far down that is, the outermost being 0.
pub fn breadcrumb(kit: &Toolkit, path: &[String], on_jump: impl Fn(usize) + 'static) -> UIElement {
    let row = kit.element(Plain);
    row.add_class("__graph-breadcrumb__");
    let on_jump = Rc::new(on_jump);
    for (level, name) in path.iter().enumerate() {
        let segment = kit.element(Button::new(kit));
        let is_last = level + 1 == path.len();
        segment.add_class(if is_last {
            "__graph-breadcrumb_current__"
        } else {
            "__graph-breadcrumb_segment__"
        });
        segment.set_active(!is_last);
        if let Some(button) = segment.widget::<Button>() {
            button.set_text(name.as_str());
            if !is_last {
                let on_jump = Rc::clone(&on_jump);
                button.on_click(move |_| on_jump(level));
                let arrow = Texture::parse("icon(right_arrow_no_bar_s_light)");
                button.add_icon(arrow.unwrap_or_default(), false);
            }
        }
        row.add_child(&segment);
    }
    row
}
