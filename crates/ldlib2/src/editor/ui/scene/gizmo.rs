//! `TransformGizmo` and `GizmoView` — handles over something in a scene, to move, turn and scale it by.
//!
//! In Java it is a scene object that fetches the camera, the pointer's ray and the state of the ctrl key
//! itself, and calls back into the editor. Here it is a value. It is handed a [`GizmoView`] and a ray, and a
//! drag gives a [`Change`] for the caller to make to the target. So it can be tried without a scene, and the
//! gizmo is not borrowed while the target tells its listeners. The target itself is: a
//! [`Transform`](crate::math::Transform) calls them from inside its setter. What reads the target should
//! listen to [`SceneEditor::on_gizmo`](super::SceneEditor::on_gizmo), which comes after.
//!
//! What is drawn and what can be grabbed is worked out from the same matrix and the same numbers, and it is
//! as large on the screen wherever the target is.
//!
//! # The handles
//!
//! - Moving: an arrow for each [axis](Handle::Axis), a square for each [plane](Handle::Plane), and a box in
//!   the middle, [`Handle::Free`], for the plane of the screen. All of them keep the point that was grabbed
//!   under the pointer.
//! - Turning: a ring for each axis, of which only the half in front is drawn and can be grabbed, a ring
//!   around them for the plane of the [screen](Handle::Screen), and anywhere else in the
//!   [ball](Handle::Trackball) turns it freely.
//! - Scaling: a box for each axis, which adds, and the squares and the [middle](Handle::Uniform), which
//!   multiply, so that what is scaled along several axes keeps its shape.
//!
//! # What was dropped
//!
//! - `createRingCollisionBox`, which Java keeps for whoever may be using it, and does not use.
//! - `Mode.NONE` is no [`Mode`].
//!
//! # Deviations
//!
//! - What a drag is of is fixed when it begins. In Java a planar handle asks the mode again on every move.

use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

use glam::{DVec3, Mat4, Quat, Vec2, Vec3, Vec4};

use super::shapes::{Arc, SceneItem, across, cube, quad, revolved, sector, tube};
use crate::gui::ui::elements::scene::SceneCamera;
use crate::math::{ITransform, Ray};
use crate::utils::ray::clip;
use crate::utils::shape::{Aabb, Vector3fHelper};

/// `BASE_SCALE` — how much of half the view a unit of the gizmo is.
const BASE_SCALE: f32 = 0.23;
/// `AXIS_LENGTH` — how far out the arrows and boxes are, where to aim for one.
pub const AXIS_LENGTH: f32 = 1.0;
const SHAFT: f32 = 0.02;
/// The tip of an arrow: how wide, and how long.
const TIP: (f32, f32) = (0.07, 0.22);
/// `PLANE_MIN` and `PLANE_MAX` — where a square begins and ends, along both of its axes.
const PLANE: (f32, f32) = (0.3, 0.55);
/// `PLANE_CENTRE` — the middle of a square, along both.
pub const PLANE_CENTER: f32 = (PLANE.0 + PLANE.1) / 2.0;
/// How much further than it is drawn a box can be grabbed.
const MARGIN: f32 = 0.04;
/// Half of a box at the end of an axis, and of the one in the middle.
const BOXES: (f32, f32) = (0.08, 0.1);
/// `MIN_SCALE_FACTOR`. Past zero it would be turned inside out.
const LEAST_FACTOR: f32 = 0.01;
/// `RING_RADIUS`, and `TRACKBALL_RADIUS`.
pub const RING: f32 = 1.0;
/// `SCREEN_RING_RADIUS`.
pub const SCREEN_RING: f32 = 1.28;
const RING_TUBE: f32 = 0.032;
/// `RING_PICK_TOLERANCE` — how far beside a ring it can be grabbed.
const RING_REACH: f32 = 0.09;
/// `RING_FRONT_BIAS` — how much more than half of a ring is there. Seen from the front all of it is half.
const FRONT: f32 = 0.05;
/// `PICK_REACH` — how far behind the middle a ray still goes.
const REACH: f32 = 4.0;
const RING_SEGMENTS: usize = 64;
const RING_SIDES: usize = 6;

const YELLOW: Vec4 = Vec4::new(1.0, 1.0, 0.0, 1.0);
const NEUTRAL: Vec4 = Vec4::new(0.85, 0.85, 0.85, 1.0);

/// `Mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `TRANSLATE`.
    Translate,
    /// `ROTATE`.
    Rotate,
    /// `SCALE`.
    Scale,
}

/// `Space` — whose axes the handles are along. Scaling is always along the target's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Space {
    /// `LOCAL`.
    #[default]
    Local,
    /// `GLOBAL`.
    Global,
}

/// `Handle`. An axis is 0, 1 or 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// `AXIS_X` and its likes.
    Axis(usize),
    /// `PLANE_X` and its likes — across that axis. It scales the other two.
    Plane(usize),
    /// `SCREEN`.
    Screen,
    /// `TRACKBALL`.
    Trackball,
    /// `UNIFORM`.
    Uniform,
    /// `FREE`.
    Free,
}

/// `GizmoView` — how the gizmo is seen: a camera, and the size of what it fills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoView {
    /// Where it is looked at from.
    pub camera: SceneCamera,
    /// How large the view is.
    pub size: Vec2,
}

impl GizmoView {
    fn way(&self) -> Vec3 {
        (self.camera.center - self.camera.eye()).normalize_or(Vec3::NEG_Z)
    }

    /// `viewHalfHeight` — how much of the world half the height of the view is, that far from the eye.
    fn half_height(&self, distance: f32) -> f32 {
        let scale = self.camera.projection(self.size).y_axis.y;
        if self.camera.is_ortho {
            1.0 / scale
        } else {
            distance / scale
        }
    }

    /// The ray through a point of the view, long enough for anything there is. `SceneEditor.getMouseRay`.
    ///
    /// Without a perspective it starts well behind the eye, for that is beside what it looks at. In Java it
    /// goes to what was drawn there, and without anything drawn there is none.
    pub fn ray(&self, at: Vec2) -> Option<Ray> {
        let (start, way) = self.camera.ray(at, self.size)?;
        if !self.camera.is_ortho {
            return Some(Ray::directed(start, way, Self::FAR));
        }
        let back = (self.camera.range * self.camera.zoom * 2.0).max(Self::BEHIND);
        let beside = start + way * (self.camera.eye() - start).dot(way);
        Some(Ray::directed(beside - way * back, way, back + Self::FAR))
    }

    /// How far something can be and still be clicked.
    const FAR: f32 = 1000.0;
    /// `ORTHO_RAY_PULLBACK`.
    const BEHIND: f32 = 256.0;
}

/// What a drag makes of the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// `position(…)`, in the world.
    Position(Vec3),
    /// `rotation(…)`, in the world.
    Rotation(Quat),
    /// `localScale(…)`.
    Scale(Vec3),
}

impl Change {
    /// Makes it. Under a parent that is scaled to nothing there is no way to be somewhere in the world, and
    /// the target stays where it is.
    pub fn apply(self, target: &Target) {
        let mut target = target.borrow_mut();
        match self {
            Self::Position(position) => {
                let before = target.local_position();
                target.set_position(position);
                if !target.local_position().is_finite() {
                    target.set_local_position(before);
                }
            }
            Self::Rotation(rotation) => target.set_rotation(rotation),
            Self::Scale(scale) => target.set_local_scale(scale),
        }
    }
}

/// `targetTransform` — anything that can be moved.
pub type Target = Rc<RefCell<dyn ITransform>>;

/// What was grabbed, and where.
#[derive(Clone, Copy, Debug)]
enum Grab {
    /// `dragGrabOffset` — a point of a plane, from the middle.
    Slide(Vec3),
    /// `dragBallStart` and `dragBallRadius` — a point of the ball.
    Ball { from: Vec3, radius: f32 },
    /// A point of a ring: `dragStartHandleDir`, `dragPrevRaw`, `dragRotateAccum` and `dragRotateAngle`.
    Turn {
        from: Vec3,
        raw: f32,
        whole: f32,
        shown: f32,
    },
    /// `dragStartParam` — how far along a line.
    Along(f32),
}

/// The state of a drag, in the world, as it was when it began.
#[derive(Clone, Debug)]
struct GizmoDrag {
    handle: Handle,
    /// The line it is along, or what the plane it is in is across.
    axis: Vec3,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    grab: Grab,
    readout: Option<String>,
}

type Filter = Rc<dyn Fn(Handle) -> bool>;

/// `TransformGizmo`.
#[derive(Clone)]
pub struct TransformGizmo {
    target: Option<Target>,
    mode: Option<Mode>,
    space: Space,
    /// `enabled`.
    pub is_enabled: bool,
    /// `snapTranslate` — the steps it goes in with ctrl, in blocks.
    pub snap_translate: f32,
    /// `snapScale`.
    pub snap_scale: f32,
    /// `snapRotate`, in radians.
    pub snap_rotate: f32,
    filter: Filter,
    hovered: Option<Handle>,
    drag: Option<GizmoDrag>,
}

impl Default for TransformGizmo {
    fn default() -> Self {
        Self {
            target: None,
            mode: None,
            space: Space::Local,
            is_enabled: true,
            snap_translate: 0.25,
            snap_scale: 0.25,
            snap_rotate: 15.0_f32.to_radians(),
            filter: Rc::new(|_| true),
            hovered: None,
            drag: None,
        }
    }
}

fn axis(index: usize) -> Vec3 {
    Vec3::AXES[index.min(2)]
}

/// Rounds to a step. One of zero is none.
fn snapped(value: f32, step: f32) -> f32 {
    if step > 0.0 {
        (value / step).round() * step
    } else {
        value
    }
}

/// `rayPlaneIntersect`. `None` for a plane that is seen from its edge, or is behind the eye.
fn on_plane(ray: &Ray, point: Vec3, normal: Vec3) -> Option<Vec3> {
    let along = ray.direction().dot(normal);
    if along.abs() < 1e-6 * ray.direction().length() {
        return None;
    }
    let share = (point - ray.start_pos).dot(normal) / along;
    (share >= 0.0).then(|| ray.point(share))
}

/// `ballPoint` — which way from the middle of a ball a ray comes upon it. One that misses it is taken to
/// where it comes closest, so that a drag goes on around the rim.
fn on_ball(ray: &Ray, center: Vec3, radius: f32) -> Vec3 {
    let way = ray.direction().normalize_or_zero();
    let start = ray.start_pos - center;
    let along = start.dot(way);
    let inside = along * along - (start.length_squared() - radius * radius);
    let point = start + way * (-along - inside.max(0.0).sqrt());
    point.normalize_or(Vec3::Z)
}

/// `fmt`.
fn numbers(vector: Vec3) -> String {
    format!("{:.2}, {:.2}, {:.2}", vector.x, vector.y, vector.z)
}

impl TransformGizmo {
    // ---- what it is about ----

    /// `getTargetTransform`.
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// `setTargetTransform`. Another one ends a drag.
    pub fn set_target(&mut self, target: Option<Target>) {
        let is_same = match (&self.target, &target) {
            (Some(own), Some(other)) => std::ptr::addr_eq(Rc::as_ptr(own), Rc::as_ptr(other)),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            self.drag = None;
            self.target = target;
        }
    }

    /// `getMode`. Without one there is no gizmo.
    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    /// `setMode`. Another one ends a drag.
    pub fn set_mode(&mut self, mode: Option<Mode>) {
        if self.mode != mode {
            self.mode = mode;
            self.drag = None;
        }
    }

    /// `getSpace`.
    pub fn space(&self) -> Space {
        self.space
    }

    /// `setSpace`. Another one ends a drag.
    pub fn set_space(&mut self, space: Space) {
        if self.space != space {
            self.space = space;
            self.drag = None;
        }
    }

    /// `setHandleFilter` — which handles there are, for a target that cannot do all of it. The others are
    /// neither drawn nor grabbed.
    pub fn set_filter(&mut self, filter: impl Fn(Handle) -> bool + 'static) {
        self.filter = Rc::new(filter);
    }

    /// `isActive` — whether it is there, to be seen and grabbed: its target and its mode.
    fn active(&self) -> Option<(&Target, Mode)> {
        let target = self.target.as_ref().filter(|_| self.is_enabled)?;
        Some((target, self.mode?))
    }

    /// `isActive`.
    pub fn is_active(&self) -> bool {
        self.active().is_some()
    }

    /// `isDragging`.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// `activeHandle` — what is dragged, or else under the pointer.
    pub fn handle(&self) -> Option<Handle> {
        self.drag.as_ref().map(|drag| drag.handle).or(self.hovered)
    }

    /// `getReadoutText` — how far the drag has come, to show at the pointer.
    pub fn readout(&self) -> Option<&str> {
        self.drag.as_ref()?.readout.as_deref()
    }

    // ---- where it is ----

    fn position(&self) -> Vec3 {
        self.target
            .as_ref()
            .map_or(Vec3::ZERO, |target| target.borrow().position())
    }

    /// `orientation`.
    fn orientation(&self) -> Quat {
        match &self.target {
            Some(target) if self.mode == Some(Mode::Scale) || self.space == Space::Local => {
                target.borrow().rotation()
            }
            _ => Quat::IDENTITY,
        }
    }

    fn world_axis(&self, index: usize) -> Vec3 {
        (self.orientation() * axis(index)).normalize_or(axis(index))
    }

    /// `getGizmoScale` — how large a unit of it is in the world, so that it is always as large on the screen.
    pub fn scale(&self, view: &GizmoView) -> f32 {
        let distance = view.camera.eye().distance(self.position());
        let scale = view.half_height(distance) * BASE_SCALE;
        if scale.is_finite() && scale > 1e-6 {
            scale
        } else {
            1.0
        }
    }

    /// `getScreenAxis` — from the eye to the gizmo, so that a ring around it is a circle.
    pub fn screen_axis(&self, view: &GizmoView) -> Vec3 {
        if view.camera.is_ortho {
            view.way()
        } else {
            (self.position() - view.camera.eye()).normalize_or(view.way())
        }
    }

    /// `getScreenDiagonal` — up and to the right on the screen, which is larger for [`Handle::Uniform`].
    pub fn screen_diagonal(view: &GizmoView) -> Vec3 {
        let way = view.way();
        let right = way.cross(Vec3::Y).normalize_or(across(way));
        (right + right.cross(way)).normalize()
    }

    /// `gizmoMatrix`.
    fn matrix(&self, view: &GizmoView) -> Mat4 {
        let scale = Vec3::splat(self.scale(view));
        Mat4::from_scale_rotation_translation(scale, self.orientation(), self.position())
    }

    /// `dragAxisFor`.
    fn axis_of(&self, handle: Handle, mode: Mode, view: &GizmoView) -> Vec3 {
        match handle {
            Handle::Axis(index) => self.world_axis(index),
            Handle::Plane(index) if mode == Mode::Scale => {
                let others = (0..3).filter(|other| *other != index);
                others
                    .map(|other| self.world_axis(other))
                    .sum::<Vec3>()
                    .normalize_or(Vec3::Y)
            }
            Handle::Plane(index) => self.world_axis(index),
            Handle::Uniform => Self::screen_diagonal(view),
            Handle::Screen | Handle::Trackball | Handle::Free => self.screen_axis(view),
        }
    }

    // ---- picking ----

    /// `centreHandle`.
    fn center_handle(mode: Mode) -> Option<Handle> {
        match mode {
            Mode::Translate => Some(Handle::Free),
            Mode::Scale => Some(Handle::Uniform),
            Mode::Rotate => None,
        }
    }

    /// `pickHandle` — which handle a ray would grab.
    pub fn pick(&self, view: &GizmoView, ray: &Ray) -> Option<Handle> {
        let (_, mode) = self.active()?;
        if mode == Mode::Rotate {
            return self.pick_ring(view, ray);
        }
        let local = ray.transformed(self.matrix(view).inverse());
        // Past the middle, however far away it starts.
        let reach = local.start_pos.length() + REACH;
        let local = Ray::directed(local.start_pos, local.direction(), reach);
        let (start, end) = (local.start_pos.as_dvec3(), local.end_pos.as_dvec3());
        // The middle first, for every axis goes through it.
        let planes = (0..3).map(Handle::Plane);
        let all = Self::center_handle(mode).into_iter().chain(planes);
        let mut all = all.chain((0..3).map(Handle::Axis));
        all.find(|handle| {
            (self.filter)(*handle) && clip(&[collider(*handle)], start, end).is_some()
        })
    }

    /// `pickRotateHandle` — the ring that is nearest to the eye, or else the ball.
    fn pick_ring(&self, view: &GizmoView, ray: &Ray) -> Option<Handle> {
        let (center, scale) = (self.position(), self.scale(view));
        let screen = self.screen_axis(view);
        let along = |handle: Handle, normal: Vec3, radius: f32| {
            let hit = on_plane(ray, center, normal).filter(|_| (self.filter)(handle))?;
            let away = (hit.distance(center) - radius * scale).abs();
            // What is not drawn is not there. The outer ring faces the eye, and has no other half.
            let is_front =
                handle == Handle::Screen || (hit - center).normalize_or_zero().dot(screen) < FRONT;
            (away <= RING_REACH * scale && is_front).then(|| (hit.distance(ray.start_pos), handle))
        };
        let rings = (0..3).map(|index| along(Handle::Axis(index), self.world_axis(index), RING));
        let rings = rings
            .chain([along(Handle::Screen, screen, SCREEN_RING)])
            .flatten();
        let nearest = rings
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, handle)| handle);
        nearest.or_else(|| {
            let way = ray.direction().normalize_or_zero();
            let to = center - ray.start_pos;
            let ahead = to.dot(way);
            let is_in =
                ahead >= 0.0 && to.length_squared() - ahead * ahead <= (RING * scale).powi(2);
            (is_in && (self.filter)(Handle::Trackball)).then_some(Handle::Trackball)
        })
    }

    /// `updateHover`. `None` when the pointer is elsewhere.
    pub fn hover(&mut self, view: &GizmoView, ray: Option<&Ray>) {
        self.hovered = ray.and_then(|ray| self.pick(view, ray));
    }

    // ---- dragging ----

    /// `onMouseClick` and `beginDrag`. False when there is no handle there.
    pub fn begin(&mut self, view: &GizmoView, ray: &Ray) -> bool {
        self.hovered = self.pick(view, ray);
        let (Some(handle), Some((target, mode))) = (self.hovered, self.active()) else {
            return false;
        };
        let (position, rotation, scale) = {
            let target = target.borrow();
            (target.position(), target.rotation(), target.local_scale())
        };
        let axis = self.axis_of(handle, mode, view);
        let on_plane = || on_plane(ray, position, axis);
        let grab = match (mode, handle) {
            (_, Handle::Free) | (Mode::Translate, Handle::Plane(_)) => {
                Grab::Slide(on_plane().map_or(Vec3::ZERO, |hit| hit - position))
            }
            (_, Handle::Trackball) => {
                let radius = RING * self.scale(view);
                let from = on_ball(ray, position, radius);
                Grab::Ball { from, radius }
            }
            (Mode::Rotate, _) => {
                let from = on_plane().map(|hit| (hit - position).normalize_or_zero());
                let from = from.filter(|from| *from != Vec3::ZERO);
                Grab::Turn {
                    from: from.unwrap_or_else(|| across(axis)),
                    raw: 0.0,
                    whole: 0.0,
                    shown: 0.0,
                }
            }
            _ => Grab::Along(along_line(ray, position, axis)),
        };
        self.drag = Some(GizmoDrag {
            handle,
            axis,
            position,
            rotation,
            scale,
            grab,
            readout: None,
        });
        true
    }

    /// `applyDrag` — what the target is once the pointer is there. With `is_snapping`, in steps. `None` when
    /// nothing is dragged, or the pointer says nothing.
    pub fn drag(&mut self, view: &GizmoView, ray: &Ray, is_snapping: bool) -> Option<Change> {
        let unit = self.scale(view);
        let step = |step: f32| if is_snapping { step } else { 0.0 };
        let (move_step, scale_step) = (step(self.snap_translate), step(self.snap_scale));
        let turn_step = step(self.snap_rotate);
        let is_scaling = self.mode == Some(Mode::Scale);
        let drag = self.drag.as_mut()?;
        let (change, readout) = match &mut drag.grab {
            Grab::Slide(offset) => {
                let to = on_plane(ray, drag.position, drag.axis)? - *offset;
                let to = Vec3::from_array(to.to_array().map(|at| snapped(at, move_step)));
                (Change::Position(to), numbers(to - drag.position))
            }
            Grab::Ball { from, radius } => {
                let turn = Quat::from_rotation_arc(*from, on_ball(ray, drag.position, *radius));
                let (axis, angle) = turn.to_axis_angle();
                let angle = snapped(angle, turn_step);
                let turn = Quat::from_axis_angle(axis, angle);
                (Change::Rotation(turn * drag.rotation), degrees(angle))
            }
            Grab::Turn {
                from,
                raw,
                whole,
                shown,
            } => {
                let hit = on_plane(ray, drag.position, drag.axis)? - drag.position;
                let to = hit.try_normalize()?;
                let now = Vector3fHelper::signed_angle(*from, to, drag.axis);
                // It jumps at half a turn, and the target does not.
                let moved = now - *raw;
                *whole += moved - (moved / TAU).round() * TAU;
                *raw = now;
                *shown = snapped(*whole, turn_step);
                let turn = Quat::from_axis_angle(drag.axis, *shown);
                (Change::Rotation(turn * drag.rotation), degrees(*shown))
            }
            Grab::Along(from) => {
                let moved = along_line(ray, drag.position, drag.axis) - *from;
                if is_scaling {
                    let moved = moved / unit;
                    match drag.handle {
                        Handle::Axis(index) => {
                            let mut scale = drag.scale;
                            scale[index] = snapped(scale[index] + moved, scale_step);
                            (Change::Scale(scale), numbers(scale))
                        }
                        handle => {
                            let factor = snapped(1.0 + moved, scale_step).max(LEAST_FACTOR);
                            let mut scale = drag.scale * factor;
                            if let Handle::Plane(kept) = handle {
                                scale[kept] = drag.scale[kept];
                            }
                            (
                                Change::Scale(scale),
                                format!("×{factor:.2}  {}", numbers(scale)),
                            )
                        }
                    }
                } else {
                    let by = drag.axis * snapped(moved, move_step);
                    (Change::Position(drag.position + by), numbers(by))
                }
            }
        };
        drag.readout = Some(readout);
        Some(change)
    }

    /// `finishDrag`. False when there was none.
    pub fn finish(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// `cancelDrag` — ends it, with what puts the target back.
    pub fn cancel(&mut self) -> Option<Change> {
        let drag = self.drag.take()?;
        Some(match self.mode? {
            Mode::Translate => Change::Position(drag.position),
            Mode::Rotate => Change::Rotation(drag.rotation),
            Mode::Scale => Change::Scale(drag.scale),
        })
    }

    // ---- drawing ----

    /// Whether a handle is drawn. While one is dragged the others are not, but for those that say what
    /// happens to the target.
    fn is_shown(&self, handle: Handle, mode: Mode) -> bool {
        if !(self.filter)(handle) {
            return false;
        }
        let Some(drag) = &self.drag else {
            return true;
        };
        match (handle, drag.handle) {
            (own, dragged) if own == dragged => true,
            (Handle::Axis(_), Handle::Trackball | Handle::Uniform) => true,
            (Handle::Axis(index), Handle::Plane(plane)) => mode == Mode::Scale && index != plane,
            (Handle::Screen, Handle::Trackball) => true,
            _ => false,
        }
    }

    /// `isAxisHighlighted` and `isPlaneHighlighted` — whether a handle is what would move.
    fn is_lit(&self, handle: Handle, mode: Mode) -> bool {
        match (handle, self.handle()) {
            (_, None) => false,
            (Handle::Axis(_), Some(Handle::Uniform)) => true,
            (Handle::Axis(index), Some(Handle::Plane(plane))) => {
                mode == Mode::Scale && index != plane
            }
            (own, Some(other)) => own == other,
        }
    }

    fn color(&self, handle: Handle, mode: Mode) -> Vec4 {
        if self.is_lit(handle, mode) {
            return YELLOW;
        }
        match handle {
            Handle::Axis(index) | Handle::Plane(index) => axis(index).extend(1.0),
            _ => NEUTRAL,
        }
    }

    /// `draw` — all of it, in the world and over everything in it. Nothing while it is not
    /// [active](Self::is_active).
    pub fn draw(&self, view: &GizmoView) -> Vec<SceneItem> {
        let Some((_, mode)) = self.active() else {
            return Vec::new();
        };
        let faces = |points: Vec<Vec3>, color: Vec4| SceneItem::Faces {
            points,
            color,
            is_on_top: true,
        };
        let matrix = self.matrix(view);
        if mode == Mode::Rotate {
            return self.draw_rings(view, matrix);
        }
        let mut items = Vec::new();
        if let Some(Handle::Axis(index)) = self.drag.as_ref().map(|drag| drag.handle) {
            // `drawDragAxisGuide`.
            items.push(SceneItem::Lines {
                points: vec![axis(index) * -50.0, axis(index) * 50.0],
                color: Vec4::new(1.0, 1.0, 1.0, 0.6),
                is_on_top: true,
            });
        }
        for index in (0..3).filter(|index| self.is_shown(Handle::Axis(*index), mode)) {
            let color = self.color(Handle::Axis(index), mode);
            let shaft = [(0.0, 0.0), (SHAFT, 0.0), (SHAFT, AXIS_LENGTH)];
            if mode == Mode::Translate {
                let (width, length) = TIP;
                let tip = [(width, AXIS_LENGTH), (0.0, AXIS_LENGTH + length)];
                let arrow = [&shaft[..], &tip].concat();
                items.push(faces(revolved(&arrow, axis(index), 12), color));
            } else {
                items.push(faces(revolved(&shaft, axis(index), 12), color));
                items.push(faces(cube(axis(index) * AXIS_LENGTH, BOXES.0), color));
            }
        }
        for index in (0..3).filter(|index| self.is_shown(Handle::Plane(*index), mode)) {
            let (u, v) = (axis((index + 1) % 3), axis((index + 2) % 3));
            let corners = [
                (PLANE.0, PLANE.0),
                (PLANE.1, PLANE.0),
                (PLANE.1, PLANE.1),
                (PLANE.0, PLANE.1),
            ];
            let square = quad(corners.map(|(a, b)| u * a + v * b)).to_vec();
            let color = self.color(Handle::Plane(index), mode);
            items.push(faces(square, color * Vec4::new(1.0, 1.0, 1.0, 0.6)));
        }
        // Over the three that begin under it.
        let center = Self::center_handle(mode).filter(|handle| self.is_shown(*handle, mode));
        if let Some(center) = center {
            items.push(faces(cube(Vec3::ZERO, BOXES.1), self.color(center, mode)));
        }
        items.into_iter().map(|item| item.moved(matrix)).collect()
    }

    /// `drawRotate`. The ball first, for what comes later is over it.
    fn draw_rings(&self, view: &GizmoView, matrix: Mat4) -> Vec<SceneItem> {
        let mode = Mode::Rotate;
        let (center, scale) = (self.position(), self.scale(view));
        let screen = self.screen_axis(view);
        let faces = |points: Vec<Vec3>, color: Vec4| SceneItem::Faces {
            points,
            color,
            is_on_top: true,
        };
        let ring = |arc: Arc, thickness: f32, color: Vec4| {
            faces(
                tube(arc, thickness * scale, RING_SEGMENTS, RING_SIDES),
                color,
            )
        };
        let mut items = Vec::new();
        if self.is_shown(Handle::Trackball, mode) {
            let outline: Vec<_> = (0..=12)
                .map(|step| (PI * step as f32 / 12.0).sin_cos())
                .map(|(sin, cos)| (sin * RING * 0.99, -cos * RING * 0.99))
                .collect();
            let is_lit = self.handle() == Some(Handle::Trackball);
            let alpha = if is_lit { 0.16 } else { 0.05 };
            let ball = faces(revolved(&outline, Vec3::Y, 24), Vec3::ONE.extend(alpha));
            items.push(ball.moved(matrix));
        }
        for index in (0..3).filter(|index| self.is_shown(Handle::Axis(*index), mode)) {
            let normal = self.world_axis(index);
            let whole = Arc::whole(center, normal, RING * scale);
            // `towardEyeInPlane` — how much of the way to the eye is in the plane of the ring.
            let to_eye = -screen + normal * screen.dot(normal);
            let is_dragged = self
                .drag
                .as_ref()
                .is_some_and(|d| d.handle == Handle::Axis(index));
            let arc = if is_dragged || to_eye.length() <= FRONT {
                whole
            } else {
                // `frontArcHalfSweep`.
                let half = (-FRONT / to_eye.length()).acos();
                let start = Quat::from_axis_angle(normal, -half) * to_eye.normalize();
                Arc {
                    start,
                    sweep: half * 2.0,
                    ..whole
                }
            };
            items.push(ring(arc, RING_TUBE, self.color(Handle::Axis(index), mode)));
        }
        // `drawBallOutline` — what the halves of the rings end on.
        let outline = Arc::whole(center, screen, RING * scale);
        items.push(ring(
            outline,
            RING_TUBE / 2.0,
            Vec4::new(1.0, 1.0, 1.0, 0.22),
        ));
        if self.is_shown(Handle::Screen, mode) {
            let outer = Arc::whole(center, screen, SCREEN_RING * scale);
            items.push(ring(outer, RING_TUBE, self.color(Handle::Screen, mode)));
        }
        // `drawRotateIndicator` — how far it was turned.
        if let Some(drag) = &self.drag
            && let Grab::Turn { from, shown, .. } = drag.grab
        {
            let radius = if drag.handle == Handle::Screen {
                SCREEN_RING
            } else {
                RING
            };
            let turned = Arc {
                center,
                normal: drag.axis,
                start: from,
                radius: radius * scale,
                sweep: shown,
            };
            items.push(faces(
                sector(turned, 48),
                YELLOW * Vec4::new(1.0, 1.0, 1.0, 0.35),
            ));
            for (share, color) in [(0.0, Vec4::new(1.0, 1.0, 1.0, 0.5)), (1.0, YELLOW)] {
                items.push(SceneItem::Lines {
                    points: vec![center, center + turned.way(share) * turned.radius],
                    color,
                    is_on_top: true,
                });
            }
        }
        items
    }
}

/// `%.1f°`.
fn degrees(angle: f32) -> String {
    format!("{:.1}°", angle.to_degrees())
}

/// How far along a line the point is that the pointer is nearest to.
fn along_line(ray: &Ray, point: Vec3, way: Vec3) -> f32 {
    let direction = ray.direction().normalize_or_zero();
    let nearest = Vector3fHelper::closest_point_on_line(ray.start_pos, direction, point, way);
    (nearest - point).dot(way)
}

/// The box a handle is grabbed by, in units of the gizmo.
fn collider(handle: Handle) -> Aabb {
    let span = |min: Vec3, max: Vec3| Aabb::new(DVec3::from(min), DVec3::from(max));
    match handle {
        Handle::Axis(index) => {
            let side = (Vec3::ONE - axis(index)) * 0.1;
            span(-side, side + axis(index) * (AXIS_LENGTH + 0.2))
        }
        Handle::Plane(index) => {
            let (thin, flat) = (axis(index) * 0.02, Vec3::ONE - axis(index));
            span(
                flat * (PLANE.0 - MARGIN) - thin,
                flat * (PLANE.1 + MARGIN) + thin,
            )
        }
        _ => {
            let half = Vec3::splat(BOXES.1 + MARGIN);
            span(-half, half)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Transform;

    /// Looks at the origin between its axes, from 10 away.
    fn view(is_ortho: bool) -> GizmoView {
        GizmoView {
            camera: SceneCamera {
                center: Vec3::ZERO,
                yaw: 45.0,
                pitch: 30.0,
                zoom: 10.0,
                range: 1.0,
                is_ortho,
            },
            size: Vec2::new(400.0, 300.0),
        }
    }

    fn gizmo(mode: Mode) -> (TransformGizmo, Target) {
        let target: Target = Transform::new();
        let mut gizmo = TransformGizmo::default();
        gizmo.set_target(Some(Rc::clone(&target)));
        gizmo.set_mode(Some(mode));
        (gizmo, target)
    }

    /// The ray of a pointer that is over a point of the world.
    fn over(view: &GizmoView, point: Vec3) -> Ray {
        let seen = view.camera.projection(view.size) * view.camera.view();
        let seen = seen.project_point3(point).truncate();
        let at = (seen * Vec2::new(0.5, -0.5) + 0.5) * view.size;
        let ray = view.ray(at).unwrap();
        let beside = (point - ray.start_pos).reject_from(ray.direction());
        assert!(beside.length() < 0.02, "{point} {}", beside.length());
        ray
    }

    fn drag(gizmo: &mut TransformGizmo, target: &Target, view: &GizmoView, to: Vec3, snap: bool) {
        let change = gizmo.drag(view, &over(view, to), snap);
        change.expect("a change").apply(target);
    }

    #[test]
    fn a_handle_is_grabbed_where_it_is_seen() {
        for is_ortho in [false, true] {
            let view = view(is_ortho);
            let pick = |gizmo: &TransformGizmo, at: Vec3| {
                let at = gizmo.position() + at * gizmo.scale(&view);
                gizmo.pick(&view, &over(&view, at))
            };
            let far = Vec3::new(1.8, 1.8, 0.0);
            for (mode, middle) in [
                (Mode::Translate, Handle::Free),
                (Mode::Scale, Handle::Uniform),
            ] {
                let (gizmo, target) = gizmo(mode);
                target.borrow_mut().set_position(Vec3::new(1.0, -1.0, 2.0));
                assert_eq!(pick(&gizmo, Vec3::ZERO), Some(middle));
                assert_eq!(pick(&gizmo, far), None);
                for index in 0..3 {
                    let out = axis(index) * AXIS_LENGTH;
                    assert_eq!(pick(&gizmo, out), Some(Handle::Axis(index)), "{is_ortho}");
                    let square = (Vec3::ONE - axis(index)) * PLANE_CENTER;
                    assert_eq!(
                        pick(&gizmo, square),
                        Some(Handle::Plane(index)),
                        "{is_ortho}"
                    );
                }
            }
            let (mut gizmo, _) = gizmo(Mode::Rotate);
            assert_eq!(pick(&gizmo, far), None);
            let side = gizmo.screen_axis(&view).cross(Vec3::Y).normalize();
            assert_eq!(pick(&gizmo, side * SCREEN_RING), Some(Handle::Screen));
            for index in 0..3 {
                // The half of a ring that is in front can be grabbed, and the other is behind the ball.
                let normal = axis(index);
                let front = (-gizmo.screen_axis(&view)).reject_from(normal).normalize();
                let front = Quat::from_axis_angle(normal, 0.3) * front;
                assert_eq!(pick(&gizmo, front), Some(Handle::Axis(index)), "{is_ortho}");
                gizmo.set_filter(move |handle| handle == Handle::Axis(index));
                assert_eq!(pick(&gizmo, front), Some(Handle::Axis(index)));
                assert_eq!(pick(&gizmo, -front), None);
                gizmo.set_filter(|_| true);
            }
            gizmo.set_filter(|handle| handle == Handle::Trackball);
            assert_eq!(pick(&gizmo, Vec3::ZERO), Some(Handle::Trackball));
            gizmo.is_enabled = false;
            assert_eq!(pick(&gizmo, Vec3::ZERO), None);
        }
    }

    #[test]
    fn it_is_as_large_wherever_it_is() {
        let near = view(false);
        let (gizmo, target) = gizmo(Mode::Translate);
        let scale = gizmo.scale(&near);
        let eye = near.camera.eye();
        target.borrow_mut().set_position(-eye);
        assert!(
            (gizmo.scale(&near) / scale - 2.0).abs() < 1e-4,
            "twice as far"
        );
        let flat = view(true);
        assert!((gizmo.scale(&flat) - 10.0 * 300.0 / 400.0 * BASE_SCALE).abs() < 1e-5);
        // A view without an area has no scale to say.
        let none = GizmoView {
            size: Vec2::ZERO,
            ..flat
        };
        assert_eq!(gizmo.scale(&none), 1.0);
        assert_eq!(none.ray(Vec2::ZERO), None);
    }

    #[test]
    fn what_was_grabbed_stays_under_the_pointer() {
        for is_ortho in [false, true] {
            let view = view(is_ortho);
            let (mut gizmo, target) = gizmo(Mode::Translate);
            let unit = gizmo.scale(&view);
            // Along an axis, whatever else the pointer does.
            let grabbed = Vec3::Y * unit * 0.9;
            assert!(gizmo.begin(&view, &over(&view, grabbed)));
            assert_eq!(gizmo.handle(), Some(Handle::Axis(1)));
            drag(&mut gizmo, &target, &view, grabbed + Vec3::Y * 3.0, false);
            let at = target.borrow().position();
            assert!(at.abs_diff_eq(Vec3::Y * 3.0, 0.02), "{at}");
            assert_eq!(gizmo.readout().map(|text| &text[..6]), Some("0.00, "));
            drag(&mut gizmo, &target, &view, grabbed + Vec3::Y * 1.1, true);
            assert!(
                target.borrow().position().abs_diff_eq(Vec3::Y, 1e-4),
                "in steps"
            );
            assert_eq!(gizmo.cancel(), Some(Change::Position(Vec3::ZERO)));
            assert!(gizmo.cancel().is_none() && !gizmo.finish());

            // In a plane.
            target.borrow_mut().set_position(Vec3::ZERO);
            let grabbed = Vec3::new(PLANE_CENTER, 0.0, PLANE_CENTER) * unit;
            assert!(gizmo.begin(&view, &over(&view, grabbed)));
            let by = Vec3::new(2.0, 0.0, -1.0);
            drag(&mut gizmo, &target, &view, grabbed + by, false);
            let at = target.borrow().position();
            assert!(at.abs_diff_eq(by, 0.02), "{at}");
            assert!(gizmo.finish());
        }
    }

    #[test]
    fn a_target_under_nothing_stays_where_it_is() {
        let (parent, child) = (Transform::new(), Transform::new());
        Transform::set_parent(&child, Some(&parent), false);
        child.borrow_mut().set_local_position(Vec3::X);
        parent
            .borrow_mut()
            .set_local_scale(Vec3::new(1.0, 0.0, 1.0));
        let target: Target = child.clone();
        Change::Position(Vec3::splat(2.0)).apply(&target);
        assert_eq!(child.borrow().local_position(), Vec3::X);
        parent.borrow_mut().set_local_scale(Vec3::ONE);
        assert_eq!(child.borrow().position(), Vec3::X);
    }

    #[test]
    fn its_axes_are_those_of_the_target_or_the_world() {
        let view = view(false);
        let (mut gizmo, target) = gizmo(Mode::Translate);
        target.borrow_mut().set_rotation(Quat::from_rotation_z(0.5));
        assert!(
            gizmo
                .world_axis(0)
                .abs_diff_eq(Quat::from_rotation_z(0.5) * Vec3::X, 1e-5)
        );
        assert!(gizmo.begin(
            &view,
            &over(&view, gizmo.world_axis(0) * gizmo.scale(&view))
        ));
        gizmo.set_space(Space::Global);
        assert!(!gizmo.is_dragging(), "it is about something else now");
        assert_eq!(gizmo.world_axis(0), Vec3::X);
        gizmo.set_mode(Some(Mode::Scale));
        assert_ne!(gizmo.world_axis(0), Vec3::X, "one scales along its own");
        gizmo.set_target(None);
        assert!(!gizmo.is_active() && gizmo.draw(&view).is_empty());
        assert!(!gizmo.begin(&view, &over(&view, Vec3::ZERO)));
    }

    #[test]
    fn a_ring_turns_it_as_far_as_the_pointer_goes_around() {
        let view = view(false);
        let (mut gizmo, target) = gizmo(Mode::Rotate);
        let unit = gizmo.scale(&view);
        let front = (-gizmo.screen_axis(&view)).reject_from(Vec3::Y).normalize();
        let at = |angle: f32| Quat::from_rotation_y(angle) * front * unit;
        assert!(gizmo.begin(&view, &over(&view, at(0.0))));
        assert_eq!(gizmo.handle(), Some(Handle::Axis(1)));
        // More than once around, also behind the ball.
        for step in 1..=30 {
            drag(&mut gizmo, &target, &view, at(step as f32 * 0.25), false);
        }
        assert_eq!(gizmo.readout(), Some("429.7°"));
        let turned = target.borrow().rotation();
        assert!(turned.angle_between(Quat::from_rotation_y(7.5)) < 0.01);
        drag(&mut gizmo, &target, &view, at(7.6), true);
        assert_eq!(gizmo.readout(), Some("435.0°"));
        let change = gizmo.cancel().unwrap();
        change.apply(&target);
        assert!(target.borrow().rotation().angle_between(Quat::IDENTITY) < 1e-3);
    }

    #[test]
    fn the_ball_turns_with_the_pointer_and_back() {
        let view = view(false);
        let (mut gizmo, target) = gizmo(Mode::Rotate);
        gizmo.set_filter(|handle| handle == Handle::Trackball);
        let start = Quat::from_rotation_x(0.4);
        target.borrow_mut().set_rotation(start);
        let unit = gizmo.scale(&view);
        let toward = -gizmo.screen_axis(&view) * unit;
        let grabbed = Quat::from_rotation_y(0.2) * toward;
        assert!(gizmo.begin(&view, &over(&view, grabbed)));
        drag(
            &mut gizmo,
            &target,
            &view,
            Quat::from_rotation_y(0.8) * grabbed,
            false,
        );
        let turned = target.borrow().rotation() * start.inverse();
        let moved = turned * grabbed.normalize();
        let to = (Quat::from_rotation_y(0.8) * grabbed).normalize();
        assert!(moved.abs_diff_eq(to, 0.03), "{moved} {to}");
        // Far beside the ball it goes on, and at the start it is as it was.
        drag(&mut gizmo, &target, &view, Vec3::Y * 4.0, false);
        assert!(target.borrow().rotation().is_finite());
        drag(&mut gizmo, &target, &view, grabbed, false);
        assert!(target.borrow().rotation().angle_between(start) < 0.01);
    }

    #[test]
    fn several_axes_keep_their_proportions() {
        let view = view(false);
        let (mut gizmo, target) = gizmo(Mode::Scale);
        let before = Vec3::new(1.0, 2.0, 3.0);
        target.borrow_mut().set_local_scale(before);
        let unit = gizmo.scale(&view);
        assert!(gizmo.begin(&view, &over(&view, Vec3::X * unit)));
        drag(&mut gizmo, &target, &view, Vec3::X * unit * 1.5, false);
        let scale = target.borrow().local_scale();
        assert!(
            scale.abs_diff_eq(Vec3::new(1.5, 2.0, 3.0), 0.02),
            "it adds: {scale}"
        );
        gizmo.cancel().unwrap().apply(&target);

        let diagonal = TransformGizmo::screen_diagonal(&view) * unit;
        assert!(gizmo.begin(&view, &over(&view, Vec3::ZERO)));
        drag(&mut gizmo, &target, &view, diagonal, false);
        let scale = target.borrow().local_scale();
        assert!(
            scale.abs_diff_eq(before * 2.0, 0.1),
            "it multiplies: {scale}"
        );
        drag(&mut gizmo, &target, &view, diagonal * -3.0, false);
        assert_eq!(target.borrow().local_scale(), before * LEAST_FACTOR);
        drag(&mut gizmo, &target, &view, diagonal * 0.6, true);
        assert_eq!(target.borrow().local_scale(), before * 1.5);
        assert!(gizmo.readout().unwrap().starts_with("×1.50"));
        gizmo.cancel().unwrap().apply(&target);

        let square = Vec3::new(0.0, PLANE_CENTER, PLANE_CENTER) * unit;
        assert!(gizmo.begin(&view, &over(&view, square)));
        drag(
            &mut gizmo,
            &target,
            &view,
            square + square.normalize() * unit,
            false,
        );
        let scale = target.borrow().local_scale();
        assert!(scale.x == 1.0 && scale.y > 3.8 && (scale.z / scale.y - 1.5).abs() < 1e-3);
    }

    #[test]
    fn what_is_drawn_says_what_would_move() {
        let view = view(false);
        let colors = |gizmo: &TransformGizmo| {
            let items = gizmo.draw(&view).into_iter();
            let colors = items.map(|item| match item {
                SceneItem::Faces {
                    color, is_on_top, ..
                } if is_on_top => color,
                SceneItem::Lines { color, .. } => color,
                other => panic!("{other:?}"),
            });
            colors.collect::<Vec<_>>()
        };
        let lit = |gizmo: &TransformGizmo| {
            let colors = colors(gizmo).into_iter();
            colors
                .filter(|color| color.truncate() == YELLOW.truncate())
                .count()
        };
        let (mut gizmo, target) = gizmo(Mode::Translate);
        assert_eq!((colors(&gizmo).len(), lit(&gizmo)), (7, 0));
        let unit = gizmo.scale(&view);
        gizmo.hover(&view, Some(&over(&view, Vec3::X * unit)));
        assert_eq!(lit(&gizmo), 1);
        gizmo.hover(&view, None);
        assert_eq!(lit(&gizmo), 0);
        gizmo.begin(&view, &over(&view, Vec3::X * unit));
        assert_eq!(colors(&gizmo).len(), 2, "the arrow, and the line it is on");
        gizmo.set_mode(Some(Mode::Scale));
        gizmo.hover(&view, Some(&over(&view, Vec3::ZERO)));
        assert_eq!(lit(&gizmo), 7, "all of the axes, and the middle");

        gizmo.set_mode(Some(Mode::Rotate));
        gizmo.hover(&view, None);
        assert_eq!(colors(&gizmo).len(), 6);
        let front = (-gizmo.screen_axis(&view)).reject_from(Vec3::Y).normalize() * unit;
        gizmo.begin(&view, &over(&view, front));
        drag(
            &mut gizmo,
            &target,
            &view,
            Quat::from_rotation_y(0.5) * front,
            false,
        );
        assert_eq!(
            colors(&gizmo).len(),
            5,
            "a ring, the outline, and how far it is"
        );
        // It is where the target is.
        target.borrow_mut().set_position(Vec3::splat(100.0));
        for item in gizmo.draw(&view) {
            let (SceneItem::Faces { points, .. } | SceneItem::Lines { points, .. }) = item else {
                panic!("a shape");
            };
            let reach = gizmo.scale(&view) * 1.4;
            assert!(
                points
                    .iter()
                    .all(|point| point.distance(Vec3::splat(100.0)) < reach)
            );
        }
    }
}
