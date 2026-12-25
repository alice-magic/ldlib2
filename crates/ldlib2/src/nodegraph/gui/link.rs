//! `ModelElement.graphView` — how a panel or an editor gets at the canvas it is about.
//!
//! Every element of Java's has a field for it, set when the element is added and cleared when it is
//! removed, and a null check wherever it is used. A panel here is beside the canvas and not in it, so
//! it has a [`CanvasLink`]: weak, for the canvas may go first, and only good for a moment at a time,
//! for whoever else is in the middle of something has the graph.

use glam::{Vec2, Vec3};
use uuid::Uuid;

use super::area::Area;
use super::canvas::GraphView;
use super::command::{Command, CommandError, Outcome};
use super::element::GraphCanvas;
use crate::gui::ui::widget::{UIElement, WeakUIElement};
use crate::nodegraph::graph::GraphModel;

/// See [the module](self). A clone leads to the same canvas.
#[derive(Clone)]
pub struct CanvasLink(WeakUIElement);

impl CanvasLink {
    /// To the canvas `element` is. `None` when it is none.
    pub fn new(element: &UIElement) -> Option<Self> {
        element.widget::<GraphCanvas>()?;
        Some(Self(element.downgrade()))
    }

    /// The canvas, while there is one.
    pub fn canvas(&self) -> Option<UIElement> {
        self.0.upgrade()
    }

    /// [`GraphCanvas::with`]. `None` as well when the canvas is gone.
    pub fn with<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> Option<R> {
        self.canvas()?.widget::<GraphCanvas>()?.with(run)
    }

    /// The same, for something the graph may refuse. Whoever listens to the canvas is told if it does.
    pub fn attempt<R>(
        &self,
        run: impl FnOnce(&mut GraphView, &mut GraphModel) -> Result<R, CommandError>,
    ) -> Option<R> {
        self.canvas()?.widget::<GraphCanvas>()?.attempt(run)
    }

    /// `dispatchCommand`. `None` when it was not done.
    pub fn dispatch(&self, command: Command) -> Option<Outcome> {
        self.attempt(|view, graph| view.dispatch(graph, command))
    }

    /// Where a place on the canvas is in the UI, whatever the canvas is transformed by.
    pub fn to_ui(&self, at: Vec2) -> Option<Vec2> {
        let laid_out = self.with(|view, _| view.viewport.to_screen(at))?;
        let pose = self.canvas()?.local_to_world();
        Some(pose.project_point3(Vec3::from((laid_out, 0.0))).truncate())
    }

    /// The box something on the canvas has, from the corner of the canvas, where an element in there
    /// would be put over it. `None` when that is nowhere.
    pub(super) fn place(
        &self,
        of: impl FnOnce(&GraphView, &GraphModel) -> Option<Area>,
    ) -> Option<Area> {
        let corner = self.canvas()?.position();
        self.with(|view, graph| {
            let area = of(view, graph)?;
            Some(Area {
                min: view.viewport.to_screen(area.min) - corner,
                max: view.viewport.to_screen(area.max) - corner,
            })
        })?
    }

    /// Whether the graph may be changed, and `uid` is in it.
    pub(super) fn can_edit(&self, uid: Uuid) -> bool {
        let can = |view: &mut GraphView, graph: &mut GraphModel| {
            !view.read_only && graph.element(uid).is_some()
        };
        self.with(can) == Some(true)
    }
}
