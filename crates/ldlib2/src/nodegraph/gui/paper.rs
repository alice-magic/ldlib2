//! `gui/wiget/` — `PlacematElement` and `StickyNoteElement`: what lies on the canvas and is no node.
//!
//! The graph knows how large they are, so there is nothing to lay out before it is drawn, and no
//! [`NodeLayout`](super::node::NodeLayout) to be kept. What is on one is put together when it is looked
//! at.
//!
//! The rest of the 24 KB is what is done to them. A placemat is moved by its title and drops nothing
//! onto the nodes on it: that is [`canvas`](super::canvas). It is resized by its edges, which is in
//! here, with the same numbers as a window: [`WindowDragHelper`]. Renaming one is
//! [`inline`](super::inline), as for everything that has a name.
//!
//! **Deviations.**
//!
//! - With a grid, only an edge that is dragged goes onto it. Java puts all four there, so that a
//!   placemat that was not on the grid jumps at the other end too.
//! - Zoomed out, a note has no text. The title of a placemat stays, for that is when it is needed.

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::GraphView;
use super::draw::{DrawItem, WHITE};
use super::node::{NodePart, ValuePlace, cut, picture, text_width};
use super::scene::NOTE_HEADER_HEIGHT;
use crate::gui::texture::Icons;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::gui::ui::util::{DragResize, ResizeHandle, WindowDragHelper};
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::{ElementRef, GraphModel};
use crate::nodegraph::widget::{PlacematModel, StickyNoteModel};

/// `RESIZE_BORDER` — how far in from its edge a placemat can be grabbed.
const RESIZE_BORDER: f32 = 5.0;
/// `TITLE_HEIGHT` and `TITLE_FONT_SIZE`.
const TITLE_HEIGHT: f32 = 24.0;
const TITLE_FONT_SIZE: f32 = 18.0;
/// `MIN_SIZE` and `MAX_SIZE`.
const LEAST_SIZE: Vec2 = Vec2::new(120.0, 60.0);
const MOST_SIZE: Vec2 = Vec2::splat(4000.0);
/// The arrow of a note, and what is around it.
const ARROW: f32 = 8.0;
const ARROW_MARGIN: f32 = 2.0;
/// Around the text of a note, and between two lines of it.
const TEXT_PADDING: f32 = 2.0;
const LINE_SPACING: f32 = 1.0;
const TEXT_COLOR: i32 = 0xFF00_0000_u32 as i32;

/// `PlacematElement.buildUI` — the mat and its title, from its corner. `size` is what it has now, which
/// is not what the graph has while it is resized.
pub(super) fn mat_items(kit: &Toolkit, mat: &PlacematModel, size: Vec2) -> Vec<DrawItem> {
    let room = size.x - RESIZE_BORDER * 2.0;
    let title = cut(kit, &mat.name, TITLE_FONT_SIZE, room);
    let free = room - text_width(kit, &title, TITLE_FONT_SIZE);
    let position = Vec2::new(
        RESIZE_BORDER + free / 2.0,
        RESIZE_BORDER + (TITLE_HEIGHT - TITLE_FONT_SIZE) / 2.0,
    );
    vec![
        DrawItem::Fill {
            area: Area::new(Vec2::ZERO, size),
            color: mat.color(),
        },
        DrawItem::Text {
            text: title,
            position,
            size: TITLE_FONT_SIZE,
            color: WHITE,
            has_shadow: true,
        },
    ]
}

/// `StickyNoteElement.buildUI` — the note, the arrow that folds it, and as many lines as there is room
/// for.
pub(super) fn note_items(
    kit: &Toolkit,
    note: &StickyNoteModel,
    size: Vec2,
    lod: GraphViewLod,
) -> Vec<DrawItem> {
    let mut items = vec![DrawItem::Fill {
        area: Area::new(Vec2::ZERO, size),
        color: note.color(),
    }];
    if lod != GraphViewLod::Full {
        return items;
    }
    let arrow = if note.collapsed {
        "right_arrow_no_bar_s_light"
    } else {
        "down_arrow_no_bar_s_light"
    };
    items.push(picture(fold_area(), Icons::get(arrow).unwrap_or_default()));
    if note.collapsed {
        return items;
    }
    let font_size = note.font_size.max(1) as f32;
    let room = size.x - TEXT_PADDING * 2.0;
    // Where a line breaks is worked out at the size of the font itself.
    let width = room * kit.game.line_height() / font_size;
    let text = [(note.content.clone(), Default::default())];
    let mut y = NOTE_HEADER_HEIGHT + TEXT_PADDING;
    for line in kit.split(&text, width) {
        if y + font_size > size.y {
            break;
        }
        items.push(DrawItem::Text {
            text: line.into_iter().map(|(text, _)| text).collect(),
            position: Vec2::new(TEXT_PADDING, y),
            size: font_size,
            color: TEXT_COLOR,
            has_shadow: false,
        });
        y += font_size + LINE_SPACING;
    }
    items
}

/// `folderIcon`.
fn fold_area() -> Area {
    let top = (NOTE_HEADER_HEIGHT - ARROW) / 2.0;
    Area::new(Vec2::new(ARROW_MARGIN, top), Vec2::splat(ARROW))
}

/// The box the text of a note is in, from its corner. `textArea`.
pub(super) fn note_text(size: Vec2) -> Area {
    Area {
        min: Vec2::new(0.0, NOTE_HEADER_HEIGHT.min(size.y)),
        max: size,
    }
}

/// What of a note is at a place, seen from its corner.
pub(super) fn note_part(note: &StickyNoteModel, size: Vec2, at: Vec2) -> Option<NodePart> {
    if fold_area().contains(at) {
        return Some(NodePart::Fold);
    }
    let is_text = !note.collapsed && note_text(size).contains(at);
    is_text.then_some(NodePart::Value(ValuePlace::Note(note.uid)))
}

/// `detectResizeHandle`, for a box that is no element.
fn handle_at(area: Area, at: Vec2, border: f32) -> Option<ResizeHandle> {
    use ResizeHandle::{Bottom, BottomLeft, BottomRight, Left, Right, Top, TopLeft, TopRight};
    if !area.contains(at) {
        return None;
    }
    let side = |axis: usize| {
        if at[axis] <= area.min[axis] + border {
            Some(false)
        } else {
            (at[axis] >= area.max[axis] - border).then_some(true)
        }
    };
    match (side(0), side(1)) {
        (Some(false), Some(false)) => Some(TopLeft),
        (Some(true), Some(false)) => Some(TopRight),
        (Some(false), Some(true)) => Some(BottomLeft),
        (Some(true), Some(true)) => Some(BottomRight),
        (Some(false), None) => Some(Left),
        (Some(true), None) => Some(Right),
        (None, Some(false)) => Some(Top),
        (None, Some(true)) => Some(Bottom),
        (None, None) => None,
    }
}

impl GraphView {
    /// `onResizeMouseDown` and `drawResizeIcon` — the edge of a placemat that is `at` that place on
    /// screen, and can be dragged. For the icon at the pointer, [`ResizeHandle::icon`]. What lies on a
    /// placemat, or in front of it, is not its edge.
    pub fn edge_at(&self, graph: &GraphModel, at: Vec2) -> Option<(Uuid, ResizeHandle)> {
        let is_mat = |uid: Uuid| matches!(graph.element(uid), Some(ElementRef::Placemat(_)));
        let in_front = self.hit_test(graph, at).map(|hit| hit.element());
        let is_free = in_front.is_none_or(is_mat);
        if self.read_only || !is_free || !self.viewport.area.contains(at) {
            return None;
        }
        let scene = self.scene(graph);
        let at = self.viewport.to_canvas(at);
        let stacked = self.stacked(graph).into_iter().rev();
        let mut mats = stacked.filter(|uid| is_mat(*uid));
        // The frontmost there, and not one below it whose edge shows through.
        let mat = mats.find(|uid| scene.area(*uid).is_some_and(|area| area.contains(at)))?;
        if !graph.capabilities(mat).has(Capabilities::RESIZABLE) {
            return None;
        }
        Some((mat, handle_at(scene.area(mat)?, at, RESIZE_BORDER)?))
    }

    /// `computeSnappedResizeRect` — the box of a placemat whose edge was dragged that far.
    pub(super) fn resized(&self, drag: &DragResize, moved: Vec2) -> Area {
        let (corner, size) =
            WindowDragHelper::compute_resize_rect(drag, moved, LEAST_SIZE, MOST_SIZE);
        let (start, free) = (Area::new(drag.start, drag.size), Area::new(corner, size));
        let snapped = Area {
            min: self.snap_point(free.min),
            max: self.snap_point(free.max),
        };
        let mut area = free;
        for axis in [0, 1] {
            // On the grid it must not become too small either.
            let is_enough = snapped.max[axis] - snapped.min[axis] >= LEAST_SIZE[axis];
            if free.min[axis] != start.min[axis] && is_enough {
                area.min[axis] = snapped.min[axis];
            }
            if free.max[axis] != start.max[axis] && is_enough {
                area.max[axis] = snapped.max[axis];
            }
        }
        area
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{graph, node};
    use super::super::fixture::{kit, texts};
    use super::*;

    #[test]
    fn an_edge_is_near_the_edge() {
        let area = Area::new(Vec2::splat(10.0), Vec2::new(100.0, 50.0));
        let at = |x: f32, y: f32| handle_at(area, Vec2::new(x, y), 5.0);
        assert_eq!(at(10.0, 10.0), Some(ResizeHandle::TopLeft));
        assert_eq!(at(110.0, 60.0), Some(ResizeHandle::BottomRight));
        assert_eq!(at(60.0, 56.0), Some(ResizeHandle::Bottom));
        assert_eq!(at(14.0, 30.0), Some(ResizeHandle::Left));
        assert_eq!(at(60.0, 30.0), None);
        assert_eq!(at(9.0, 30.0), None, "outside of it");
    }

    #[test]
    fn a_title_is_in_the_middle_and_no_wider_than_the_mat() {
        let mat = PlacematModel {
            name: "Mat".into(),
            ..PlacematModel::default()
        };
        // Three letters of twelve units each, at twice the size of the font.
        let items = mat_items(&kit(), &mat, Vec2::new(200.0, 150.0));
        let DrawItem::Text { position, size, .. } = &items[1] else {
            panic!("{items:?}");
        };
        assert_eq!((*position, *size), (Vec2::new(82.0, 8.0), 18.0));
        let items = mat_items(&kit(), &mat, Vec2::new(40.0, 150.0));
        assert_eq!(texts(&items), ["Ma"]);
    }

    #[test]
    fn a_note_has_the_lines_there_is_room_for() {
        let note = StickyNoteModel {
            content: "one two three\nfour".into(),
            font_size: 9,
            ..StickyNoteModel::default()
        };
        // Seven letters to the line.
        let size = Vec2::new(46.0, 100.0);
        let items = note_items(&kit(), &note, size, GraphViewLod::Full);
        assert_eq!(texts(&items), ["one two", "three", "four"]);
        let low = note_items(&kit(), &note, size.with_y(36.0), GraphViewLod::Full);
        assert_eq!(texts(&low), ["one two", "three"]);
        let far = note_items(&kit(), &note, size, GraphViewLod::Simplified);
        assert_eq!(far.len(), 1);
        let folded = StickyNoteModel {
            collapsed: true,
            ..note
        };
        let items = note_items(&kit(), &folded, size, GraphViewLod::Full);
        assert_eq!((items.len(), texts(&items).len()), (2, 0));
        let part = |at| note_part(&folded, size, at);
        assert_eq!(part(Vec2::splat(5.0)), Some(NodePart::Fold));
        assert_eq!(part(Vec2::splat(30.0)), None, "there is no text to edit");
    }

    #[test]
    fn a_node_on_a_mat_covers_its_edge() {
        let mut graph = graph();
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::new(200.0, 150.0));
        node(&mut graph, "Add", -10.0, 60.0);
        let mut view = GraphView::new(&graph, Default::default());
        view.viewport.area = Area::new(Vec2::ZERO, Vec2::splat(500.0));
        view.lay_out(&graph, &kit());
        let edge = |view: &GraphView, x, y| view.edge_at(&graph, Vec2::new(x, y));
        assert_eq!(edge(&view, 2.0, 40.0), Some((mat, ResizeHandle::Left)));
        assert_eq!(edge(&view, 2.0, 70.0), None);
        view.read_only = true;
        assert_eq!(edge(&view, 2.0, 40.0), None);
    }
}
