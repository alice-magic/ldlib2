//! `Scene` — blocks in a box, to look at from all sides and to pick a face of.
//!
//! # A camera, a list, and what is under the pointer
//!
//! Java's element holds a `WorldSceneRenderer`, and most of its 700 lines hand that something. What is left
//! without one is three things, and they are what a renderer is given:
//!
//! - [`SceneCamera`] — where it is looked at from. Its [`view`](SceneCamera::view) and
//!   [`projection`](SceneCamera::projection) are the two matrices Java hands to the device.
//! - [`Scene::blocks`] — what is there, from a [`VirtualLevel`].
//! - [`Scene::marks`] — the faces to put a border on.
//!
//! Java finds the block under the pointer by reading back the depth of the pixel there, and tracing from
//! the eye through that point. A camera knows the way through a pixel without any of them being drawn, so
//! [`Scene::hovered`] is [`RayTraceHelper`] along that, over the shapes of the blocks.
//!
//! # What was dropped
//!
//! - The renderer's own switches: drawing on a target of its own, caching, compiling on another thread,
//!   and letting go of all that. So are the hooks around its drawing, which are its callers' now, and
//!   the particles.
//! - `setTickWorld`. A [`VirtualLevel`] has nothing alive in it.
//! - JEI, REI and EMI, which ask for [`Scene::hovered_item`].
//! - `ClipContext`. What a ray stops at is the shapes [`Scene::set_shapes`] gives. Fluids have none.
//!
//! # Deviations
//!
//! - Letting go of the button outside of the scene ends the drag. In Java it goes on.
//! - An empty scene is around its corner. In Java its middle is where the largest and the smallest number
//!   meet.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use glam::{DVec3, Mat4, Vec2, Vec3};

use super::super::style::values::Texture;
use super::super::widget::{Drag, EventKind, UIElement, UIEvent, Widget};
use super::{Own, Toolkit, method};
use crate::math::{Eases, IEase};
use crate::utils::data::{BlockInfo, BlockPos, BlockPosFace, BlockState, ItemStack};
use crate::utils::ray::{BlockHit, RayTraceHelper};
use crate::utils::shape::Aabb;
use crate::utils::virtual_level::{BlockGetter, VirtualLevel};

/// The opening of the eye, up and down, in degrees.
const FIELD_OF_VIEW: f32 = 60.0;
/// What is nearer than the first and farther than the second is not seen.
const DEPTH: (f32, f32) = (0.1, 10_000.0);
/// How far the camera can go up and down, in degrees. Straight up there is no left or right.
const MAX_PITCH: f32 = 89.9;
/// How far the wheel goes in one notch, and between what.
const ZOOM_STEP: f32 = 0.5;
const ZOOM: (f32, f32) = (0.1, 999.0);
/// How far something moves for a pixel, at a zoom of one.
const PAN_SPEED: f32 = 0.005;
/// How far in front of the blocks a trace starts, so that it comes in from outside.
const LEAD: f64 = 0.01;

// ---- the camera ----

/// Where a [`Scene`] is looked at from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneCamera {
    /// `center` — what is in the middle.
    pub center: Vec3,
    /// `rotationYaw`, in degrees.
    pub yaw: f32,
    /// `rotationPitch`, in degrees.
    pub pitch: f32,
    /// `zoom` — how far away the eye is.
    pub zoom: f32,
    /// `range` — how much is seen in an orthographic view, times the zoom.
    pub range: f32,
    /// `useOrtho` — what is farther away is not smaller.
    pub is_ortho: bool,
}

impl Default for SceneCamera {
    fn default() -> Self {
        Self {
            center: Vec3::splat(0.5),
            yaw: -135.0,
            pitch: 25.0,
            zoom: 5.0,
            range: 1.0,
            is_ortho: false,
        }
    }
}

impl SceneCamera {
    /// `setCameraLookAt` — where the eye is. In an orthographic view that is just beside the middle, for
    /// how far away it is changes nothing.
    pub fn eye(&self) -> Vec3 {
        let distance = if self.is_ortho { 0.1 } else { self.zoom };
        self.center - self.forward() * distance
    }

    /// The way it looks.
    fn forward(&self) -> Vec3 {
        let (sin, cos) = self.yaw.to_radians().sin_cos();
        let (up, flat) = self.pitch.to_radians().sin_cos();
        -Vec3::new(cos * flat, up, sin * flat)
    }

    /// What is right and what is up on the screen.
    fn sides(&self) -> (Vec3, Vec3) {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        (right, right.cross(forward))
    }

    /// Half of what is seen in the distance of one, across and down. In an orthographic view at any.
    fn reach(&self, size: Vec2) -> Vec2 {
        let aspect = size.x / size.y;
        if self.is_ortho {
            let across = self.range * self.zoom;
            return Vec2::new(across, across / aspect);
        }
        let down = (FIELD_OF_VIEW / 2.0).to_radians().tan();
        Vec2::new(down * aspect, down)
    }

    /// The model view matrix.
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.center, Vec3::Y)
    }

    /// The projection matrix for a box of that size, with a depth from -1 to 1 as OpenGL has it.
    pub fn projection(&self, size: Vec2) -> Mat4 {
        if !self.is_ortho {
            let aspect = size.x / size.y;
            let (near, far) = DEPTH;
            return Mat4::perspective_rh_gl(FIELD_OF_VIEW.to_radians(), aspect, near, far);
        }
        let reach = self.reach(size);
        let depth = self.range * self.zoom;
        Mat4::orthographic_rh_gl(-reach.x, reach.x, -reach.y, reach.y, -depth, depth)
    }

    /// `unProject` — where a look through the point `at` of a box of that size starts, and which way it
    /// goes. `None` for a box without an area.
    pub fn ray(&self, at: Vec2, size: Vec2) -> Option<(Vec3, Vec3)> {
        if !size.cmpgt(Vec2::ZERO).all() {
            return None;
        }
        let part = (at / size - 0.5) * Vec2::new(2.0, -2.0) * self.reach(size);
        let (right, up) = self.sides();
        let aside = right * part.x + up * part.y;
        let (eye, forward) = (self.eye(), self.forward());
        Some(if self.is_ortho {
            // What is behind the eye is seen as well.
            (eye + aside - forward * DEPTH.1, forward)
        } else {
            (eye, (forward + aside).normalize())
        })
    }

    /// `onDragSourceUpdate` with the left button — goes around the middle, by so many degrees.
    fn rotated(self, by: Vec2) -> Self {
        Self {
            yaw: (self.yaw + by.x).rem_euclid(360.0),
            pitch: (self.pitch + by.y).clamp(-MAX_PITCH, MAX_PITCH),
            ..self
        }
    }

    /// The same with the middle button — moves the middle, by so many pixels.
    fn panned(self, by: Vec2) -> Self {
        let (right, up) = self.sides();
        let moved = (up * by.y - right * by.x) * self.zoom * PAN_SPEED;
        Self {
            center: self.center + moved,
            ..self
        }
    }
}

// ---- the scene ----

/// The setters of `Scene` that take a boolean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneOptions {
    /// `intractable` — the pointer does something at all.
    pub is_interactive: bool,
    /// `draggable` — the left button turns it, and the middle one moves it.
    pub is_draggable: bool,
    /// `scalable` — the wheel zooms.
    pub is_scalable: bool,
    /// `renderFacing` — the face under the pointer has a border, and the one that is picked.
    pub marks_faces: bool,
    /// `renderSelect` — the block that is picked is drawn over.
    pub marks_selected: bool,
    /// `showHoverBlockTips` — the block under the pointer has the tooltip of its item.
    pub has_tooltips: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            is_interactive: true,
            is_draggable: true,
            is_scalable: true,
            marks_faces: true,
            marks_selected: true,
            has_tooltips: false,
        }
    }
}

/// `renderBlockOverLay` — something to draw over the blocks, whatever is in front of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SceneMark {
    /// `drawFacingBorder` — a border on a face, a sixteenth of a block wide, in this colour.
    Border(BlockPosFace, i32),
    /// `RenderUtils.renderBlockOverLay` — a box around a block, a little larger than it, in this colour.
    Block(BlockPos, i32),
}

/// `0xff00ff00` — the border of what is picked.
const PICKED: i32 = 0xff00_ff00_u32 as i32;
/// `0xffffffff` — that of what is under the pointer.
const POINTED_AT: i32 = -1;
/// Red 0.6 at an alpha of 1.01, which is added to what is there.
const OVERLAY: i32 = 0xff99_0000_u32 as i32;

/// `ROTATION_DRAGGING` and `PAN_DRAGGING`.
enum SceneDrag {
    /// With the face the button went down on, `lastClickPosFace`.
    Rotate(Option<BlockPosFace>),
    Pan,
}

/// `Interpolator` — a camera on its way.
#[derive(Clone, Copy)]
struct Glide {
    from: (f32, f32),
    to: (f32, f32),
    start: u64,
    ticks: u32,
}

type Shapes = Rc<dyn Fn(&BlockState) -> Vec<Aabb>>;
type SelectListener = Rc<dyn Fn(BlockPosFace)>;

/// `Scene`.
pub struct Scene {
    kit: Toolkit,
    own: Own,
    level: RefCell<Rc<RefCell<VirtualLevel>>>,
    /// `core` — which blocks of that are shown. Shared with the filter of the level.
    core: Rc<RefCell<BTreeSet<[i32; 3]>>>,
    camera: Cell<SceneCamera>,
    options: Cell<SceneOptions>,
    shapes: RefCell<Shapes>,
    /// `lastSelectedPosFace`.
    selected: Cell<Option<BlockPosFace>>,
    on_select: RefCell<Option<SelectListener>>,
    glide: Cell<Option<Glide>>,
}

impl Scene {
    /// `new Scene()`, of an empty level.
    pub fn new(kit: &Toolkit) -> Self {
        let whole = |_: &BlockState| vec![Aabb::new(DVec3::ZERO, DVec3::ONE)];
        Self {
            kit: kit.clone(),
            own: Own::default(),
            level: RefCell::default(),
            core: Rc::default(),
            camera: Cell::default(),
            options: Cell::default(),
            shapes: RefCell::new(Rc::new(whole)),
            selected: Cell::new(None),
            on_select: RefCell::default(),
            glide: Cell::new(None),
        }
    }

    /// `createScene` — shows another level, none of it at first. A real one is behind a
    /// [`VirtualLevel::over`]. Its filter is this scene's from now on, so that whoever draws a block sees
    /// that there is none next to it, and draws that side.
    pub fn set_level(&self, level: &Rc<RefCell<VirtualLevel>>) -> &Self {
        self.core.borrow_mut().clear();
        self.selected.set(None);
        let core = Rc::clone(&self.core);
        level.borrow_mut().block_filter = Some(Box::new(move |pos: BlockPos| {
            core.borrow().contains(&pos.to_array())
        }));
        self.level.replace(Rc::clone(level));
        self.edit_camera(|camera| camera.center = Vec3::ZERO)
    }

    /// `getDummyWorld`.
    pub fn level(&self) -> Rc<RefCell<VirtualLevel>> {
        Rc::clone(&self.level.borrow())
    }

    /// `setRenderedCore` — shows these blocks of the level, with their middle in the middle. With
    /// `is_framed` the camera goes as far away as it takes to see them.
    pub fn show(&self, blocks: impl IntoIterator<Item = BlockPos>, is_framed: bool) -> &Self {
        let blocks = blocks.into_iter().map(|pos| pos.to_array()).collect();
        self.core.replace(blocks);
        let Some((min, max)) = self.bounds() else {
            return self.edit_camera(|camera| camera.center = Vec3::ZERO);
        };
        self.edit_camera(|camera| {
            camera.center = ((min + max) / 2.0).as_vec3();
            if is_framed {
                let largest = (max - min).max_element().max(1.0);
                camera.zoom = 3.5 * (largest as f32).sqrt();
            }
        })
    }

    /// The corners around everything that is shown.
    fn bounds(&self) -> Option<(DVec3, DVec3)> {
        let core = self.core.borrow();
        let corners = core.iter().map(|pos| BlockPos::from_array(*pos).as_dvec3());
        let boxes = corners.map(|corner| (corner, corner + DVec3::ONE));
        boxes.reduce(|(min, max), (from, to)| (min.min(from), max.max(to)))
    }

    /// What to draw: the blocks there are, and where.
    pub fn blocks(&self) -> Vec<(BlockPos, BlockState)> {
        let level = self.level();
        let level = level.borrow();
        let core: Vec<_> = self.core.borrow().iter().copied().collect();
        let blocks = core.into_iter().map(|pos| {
            let pos = BlockPos::from_array(pos);
            (pos, level.block_state(pos))
        });
        let air = BlockState::default();
        blocks.filter(|(_, state)| *state != air).collect()
    }

    /// `BlockState.getShape` — the boxes of a block, from its corner, that the pointer can be on. All of it
    /// at first, for which shape a block has only the game knows.
    pub fn set_shapes(&self, shapes: impl Fn(&BlockState) -> Vec<Aabb> + 'static) -> &Self {
        self.shapes.replace(Rc::new(shapes));
        self
    }

    /// The options there are.
    pub fn options(&self) -> SceneOptions {
        self.options.get()
    }

    /// `setDraggable`, `setScalable` and their like.
    pub fn set_options(&self, options: SceneOptions) -> &Self {
        self.options.set(options);
        self
    }

    // ---- the camera ----

    /// Where it is looked at from.
    pub fn camera(&self) -> SceneCamera {
        self.camera.get()
    }

    /// `setCenter`, `setZoom`, `setOrthoRange`, `setCameraYawAndPitch` and `useOrtho`.
    pub fn set_camera(&self, camera: SceneCamera) -> &Self {
        self.camera.set(camera);
        self
    }

    fn edit_camera(&self, edit: impl FnOnce(&mut SceneCamera)) -> &Self {
        let mut camera = self.camera.get();
        edit(&mut camera);
        self.set_camera(camera)
    }

    /// `setCameraYawAndPitchAnima` — turns the camera there, within so many ticks. False outside a UI, and
    /// while it is on its way already.
    pub fn glide_to(&self, yaw: f32, pitch: f32, ticks: u32) -> bool {
        let ui = self.own.get().and_then(|own| own.ui());
        let Some(ui) = ui.filter(|_| self.glide.get().is_none()) else {
            return false;
        };
        let camera = self.camera.get();
        self.glide.set(Some(Glide {
            from: (camera.yaw, camera.pitch),
            to: (yaw, pitch),
            start: ui.ticks(),
            ticks,
        }));
        true
    }

    /// Moves a camera that is on its way, before it is drawn. `partial_tick` is how far the game is into
    /// the next tick.
    pub fn advance(&self, partial_tick: f32) {
        let ui = self.own.get().and_then(|own| own.ui());
        let (Some(glide), Some(ui)) = (self.glide.get(), ui) else {
            return;
        };
        let gone = ui.ticks().saturating_sub(glide.start) as f32 + partial_tick;
        let part = (gone / glide.ticks.max(1) as f32).min(1.0);
        let part = Eases::QUAD_OUT.interpolate(part);
        self.edit_camera(|camera| {
            camera.yaw = glide.from.0 + (glide.to.0 - glide.from.0) * part;
            camera.pitch = glide.from.1 + (glide.to.1 - glide.from.1) * part;
        });
        if part >= 1.0 {
            self.glide.set(None);
        }
    }

    // ---- picking ----

    /// `getLastHoverPosFace` — the face under the pointer. `None` while something is in front of the scene.
    pub fn hovered(&self) -> Option<BlockPosFace> {
        let own = self.own.get().filter(UIElement::is_hovered)?;
        self.face_at(own.to_local(own.ui()?.pointer()))
    }

    /// `rayTrace` — the face at a point, in the space the element is laid out in.
    pub fn face_at(&self, at: Vec2) -> Option<BlockPosFace> {
        self.hit_at(at).map(|hit| hit.face)
    }

    /// `getLastHit` — the same, with the point on it.
    pub fn hit_at(&self, at: Vec2) -> Option<BlockHit> {
        let own = self.own.get()?;
        let at = at - own.content_position();
        let (start, way) = self.camera.get().ray(at, own.content_size())?;
        let (start, way) = (start.as_dvec3(), way.as_dvec3());
        // A trace goes through so many blocks and no more, and the eye can be farther away than that.
        let (enters, leaves) = crossing(self.bounds()?, start, way)?;
        let (from, to) = (start + way * (enters - LEAD), start + way * (leaves + LEAD));
        let (level, shapes) = (self.level(), Rc::clone(&self.shapes.borrow()));
        let air = BlockState::default();
        RayTraceHelper::ray_trace_range(from, to, |pos| {
            if !self.core.borrow().contains(&pos.to_array()) {
                return Vec::new();
            }
            // Not borrowed while `shapes` runs, which may look at the level itself.
            let state = level.borrow().block_state(pos);
            if state == air {
                Vec::new()
            } else {
                shapes(&state)
            }
        })
    }

    /// `getLastHoverItem` — the item of the block under the pointer.
    pub fn hovered_item(&self) -> Option<ItemStack> {
        let face = self.hovered()?;
        let state = self.level().borrow().block_state(face.pos);
        Some(BlockInfo::of(state).item_stack_form())
    }

    /// `getLastSelectedPosFace` — the face that was clicked last.
    pub fn selected(&self) -> Option<BlockPosFace> {
        self.selected.get()
    }

    /// `setOnSelected` — called for a click on a face.
    pub fn on_select(&self, listener: impl Fn(BlockPosFace) + 'static) -> &Self {
        self.on_select.replace(Some(Rc::new(listener)));
        self
    }

    /// `renderBlockOverLay` — what to draw over the blocks. While it is turned, that is the face the button
    /// went down on, and not whatever comes by under the pointer.
    pub fn marks(&self) -> Vec<SceneMark> {
        let options = self.options.get();
        let (selected, mut marks) = (self.selected.get(), Vec::new());
        let own = self.own.get();
        let drag = own.as_ref().and_then(|own| {
            let drag = own.ui()?.drag()?;
            (drag.source.as_ref() == Some(own)).then_some(drag)
        });
        let pointed_at = match drag.as_ref().and_then(Drag::object::<SceneDrag>) {
            Some(SceneDrag::Rotate(face)) => *face,
            Some(SceneDrag::Pan) => None,
            None => self.hovered(),
        };
        if options.marks_faces {
            let border = |face, color| SceneMark::Border(face, color);
            marks.extend(selected.map(|face| border(face, PICKED)));
            let other = pointed_at.filter(|face| Some(*face) != selected);
            marks.extend(other.map(|face| border(face, POINTED_AT)));
        }
        if let Some(face) = selected.filter(|_| options.marks_selected) {
            marks.push(SceneMark::Block(face.pos, OVERLAY));
        }
        marks
    }

    // ---- events ----

    fn on_mouse_down(&self, event: &mut UIEvent) {
        let options = self.options.get();
        if !options.is_interactive || event.target != event.current {
            return;
        }
        let drag = match event.button {
            0 => SceneDrag::Rotate(self.hovered()),
            2 if options.is_draggable => SceneDrag::Pan,
            _ => return,
        };
        event
            .current
            .start_drag(Drag::new(drag, Texture::default()));
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let options = self.options.get();
        if !options.is_interactive || !options.is_draggable {
            return;
        }
        let by = event.current.to_local_distance(event.delta);
        let camera = self.camera.get();
        match event.drag.as_ref().and_then(Drag::object::<SceneDrag>) {
            Some(SceneDrag::Rotate(_)) => self.set_camera(camera.rotated(by)),
            Some(SceneDrag::Pan) => self.set_camera(camera.panned(by)),
            None => self,
        };
    }

    /// `onMouseUp` — a face the button went down on and up again is picked.
    fn on_drag_end(&self, event: &mut UIEvent) {
        let drag = event.drag.as_ref().and_then(Drag::object::<SceneDrag>);
        let Some(SceneDrag::Rotate(Some(face))) = drag else {
            return;
        };
        if self.hovered() != Some(*face) {
            return;
        }
        self.selected.set(Some(*face));
        let listener = self.on_select.borrow().clone();
        if let Some(listener) = listener {
            listener(*face);
        }
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        let options = self.options.get();
        let is_here = event.target == event.current;
        if !is_here || !options.is_interactive || !options.is_scalable {
            return;
        }
        event.stop_propagation();
        let step = if event.delta.y < 0.0 {
            ZOOM_STEP
        } else {
            -ZOOM_STEP
        };
        self.edit_camera(|camera| camera.zoom = (camera.zoom + step).clamp(ZOOM.0, ZOOM.1));
    }
}

/// How far along a ray it comes into a box and goes out. `None` when it passes it, or that is behind it.
fn crossing((min, max): (DVec3, DVec3), start: DVec3, way: DVec3) -> Option<(f64, f64)> {
    let (a, b) = ((min - start) / way, (max - start) / way);
    let (mut enters, mut leaves) = (0.0_f64, f64::INFINITY);
    for axis in 0..3 {
        if way[axis] == 0.0 {
            if start[axis] < min[axis] || start[axis] > max[axis] {
                return None;
            }
            continue;
        }
        enters = enters.max(a[axis].min(b[axis]));
        leaves = leaves.min(a[axis].max(b[axis]));
    }
    (enters <= leaves && leaves.is_finite()).then_some((enters, leaves))
}

impl Widget for Scene {
    fn element_name(&self) -> &str {
        "scene"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.style().set_overflow_visible(false);
        element.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on(EventKind::DragSourceUpdate, method(element, Self::on_drag));
        element.on(EventKind::DragEnd, method(element, Self::on_drag_end));
        element.on(EventKind::MouseWheel, method(element, Self::on_wheel));
        element.on(
            EventKind::HoverTooltips,
            method(element, |own: &Self, event| {
                let item = own.hovered_item().filter(|_| own.options().has_tooltips);
                event.tooltips = item.map(|item| own.kit.game.item_tooltips(&item));
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::fixture::{Bench, click, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::utils::data::Direction;

    /// A scene of 100 by 100 with some blocks of stone.
    fn scene(bench: &Bench, blocks: &[[i32; 3]]) -> (UIElement, ModularUI) {
        let element = bench.load(r#"<scene style="width: 100; height: 100"/>"#);
        let level = Rc::new(RefCell::new(VirtualLevel::new()));
        for pos in blocks {
            let stone = BlockState::of("minecraft:stone");
            level.borrow_mut().set_block((*pos).into(), stone);
        }
        let own = of::<Scene>(&element);
        own.set_level(&level);
        own.show(blocks.iter().map(|pos| (*pos).into()), true);
        (element.clone(), bench.show(&element))
    }

    fn face(pos: [i32; 3], facing: Direction) -> Option<BlockPosFace> {
        let pos = pos.into();
        Some(BlockPosFace { pos, facing })
    }

    /// Looks along an axis, from so far away.
    fn look(own: &Scene, yaw: f32, pitch: f32, is_ortho: bool) {
        own.set_camera(SceneCamera {
            yaw,
            pitch,
            is_ortho,
            ..own.camera()
        });
    }

    #[test]
    fn the_matrices_put_a_ray_where_it_came_from() {
        let size = Vec2::new(160.0, 90.0);
        for is_ortho in [false, true] {
            let camera = SceneCamera {
                center: Vec3::new(3.0, -2.0, 7.0),
                yaw: 33.0,
                pitch: -20.0,
                is_ortho,
                ..SceneCamera::default()
            };
            let matrix = camera.projection(size) * camera.view();
            for at in [Vec2::new(80.0, 45.0), Vec2::ZERO, Vec2::new(150.0, 20.0)] {
                let (start, way) = camera.ray(at, size).unwrap();
                let far = if is_ortho { DEPTH.1 + 1.0 } else { 4.0 };
                let seen = matrix.project_point3(start + way * far);
                let back = (seen.truncate() * Vec2::new(0.5, -0.5) + 0.5) * size;
                assert!((back - at).length() < 0.2, "{is_ortho} {at} {back}");
                assert!(seen.z.abs() <= 1.0, "{is_ortho} {}", seen.z);
            }
        }
        let camera = SceneCamera::default();
        assert!((camera.eye().distance(camera.center) - 5.0).abs() < 1e-4);
        assert_eq!(camera.ray(Vec2::ZERO, Vec2::new(0.0, 5.0)), None);
    }

    #[test]
    fn the_face_under_the_pointer_is_the_nearest() {
        let bench = Bench::new();
        let (element, ui) = scene(&bench, &[[0, 0, 0], [1, 0, 0], [0, 1, 0]]);
        let own = of::<Scene>(&element);
        assert_eq!(own.camera().center, Vec3::new(1.0, 1.0, 0.5));
        assert!((own.camera().zoom - 3.5 * 2.0_f32.sqrt()).abs() < 1e-4);
        for is_ortho in [false, true] {
            // From the east, the lower one is in front of the one beside it.
            look(own, 0.0, 0.0, is_ortho);
            let at = |x: f32, y: f32| own.face_at(Vec2::new(x, y));
            assert_eq!(at(50.0, 56.0), face([1, 0, 0], Direction::East));
            assert_eq!(at(50.0, 44.0), face([0, 1, 0], Direction::East));
            assert_eq!(at(1.0, 1.0), None);
            look(own, 180.0, 0.0, is_ortho);
            assert_eq!(at(50.0, 56.0), face([0, 0, 0], Direction::West));
            look(own, 0.0, MAX_PITCH, is_ortho);
            assert_eq!(at(50.0, 40.0), face([0, 1, 0], Direction::Up));
        }
        ui.mouse_moved(Vec2::new(150.0, 50.0));
        assert_eq!(own.hovered(), None, "it is elsewhere");

        // From much farther away than a trace goes.
        look(own, 0.0, 0.0, false);
        own.edit_camera(|camera| camera.zoom = 900.0);
        assert_eq!(
            own.face_at(Vec2::splat(50.01)).unwrap().facing,
            Direction::East
        );
    }

    #[test]
    fn a_shape_can_be_smaller_than_its_block() {
        let bench = Bench::new();
        let (element, _ui) = scene(&bench, &[[0, 0, 0]]);
        let own = of::<Scene>(&element);
        look(own, 0.0, 0.0, true);
        let upper = Vec2::new(50.0, 45.0);
        assert_eq!(own.face_at(upper), face([0, 0, 0], Direction::East));
        own.set_shapes(|state| {
            assert_eq!(state.name, "minecraft:stone");
            vec![Aabb::new(DVec3::ZERO, DVec3::new(1.0, 0.5, 1.0))]
        });
        assert_eq!(own.face_at(upper), None);
        let lower = Vec2::new(50.0, 55.0);
        assert_eq!(own.face_at(lower), face([0, 0, 0], Direction::East));
    }

    #[test]
    fn a_click_picks_a_face_and_a_drag_does_not() {
        let bench = Bench::new();
        let (element, ui) = scene(&bench, &[[0, 0, 0]]);
        let own = of::<Scene>(&element);
        look(own, 0.0, 0.0, false);
        let picked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&picked);
        own.on_select(move |face| log.borrow_mut().push(face));
        ui.mouse_moved(Vec2::splat(50.0));
        let east = face([0, 0, 0], Direction::East).unwrap();
        assert_eq!(own.marks(), [SceneMark::Border(east, POINTED_AT)]);
        assert_eq!(
            own.hovered_item(),
            Some(ItemStack::of("minecraft:stone", 1))
        );
        assert_eq!(ui.tooltips(), None);
        own.set_options(SceneOptions {
            has_tooltips: true,
            ..SceneOptions::default()
        });
        assert_eq!(ui.tooltips(), Some(vec!["minecraft:stone".to_owned()]));

        click(&ui, 50.0, 50.0);
        assert_eq!((picked.take(), own.selected()), (vec![east], Some(east)));
        let marks = [
            SceneMark::Border(east, PICKED),
            SceneMark::Block(east.pos, OVERLAY),
        ];
        assert_eq!(own.marks(), marks);
        click(&ui, 2.0, 2.0);
        assert_eq!((picked.take(), own.selected()), (vec![], Some(east)));

        // Turned by a quarter, another face is there.
        drag(&ui, (50.0, 50.0), (140.0, 50.0));
        assert_eq!(own.camera().yaw, 90.0);
        assert_eq!(picked.take(), []);
        assert_eq!(
            own.face_at(Vec2::splat(50.0)).unwrap().facing,
            Direction::South
        );
    }

    #[test]
    fn the_camera_is_turned_moved_and_zoomed() {
        let bench = Bench::new();
        let (element, ui) = scene(&bench, &[[0, 0, 0]]);
        let own = of::<Scene>(&element);
        look(own, 0.0, 0.0, false);
        drag(&ui, (50.0, 50.0), (40.0, 500.0));
        assert_eq!((own.camera().yaw, own.camera().pitch), (350.0, MAX_PITCH));
        look(own, 0.0, 0.0, false);
        let before = own.camera();
        ui.mouse_moved(Vec2::splat(50.0));
        ui.mouse_pressed(Vec2::splat(50.0), 2);
        ui.mouse_moved(Vec2::new(60.0, 50.0));
        assert_eq!(own.marks(), []);
        ui.mouse_released(Vec2::new(60.0, 50.0), 2, Instant::now());
        let moved = own.camera().center - before.center;
        // Seen from the east, what is right is the north.
        assert!(
            (moved - Vec3::Z * 10.0 * PAN_SPEED * before.zoom).length() < 1e-5,
            "{moved}"
        );

        wheel(&ui, 50.0, 50.0, (0.0, -1.0));
        assert_eq!(own.camera().zoom, before.zoom + ZOOM_STEP);
        for _ in 0..20 {
            wheel(&ui, 50.0, 50.0, (0.0, 1.0));
        }
        assert_eq!(own.camera().zoom, ZOOM.0);
        let still = own.camera();
        own.set_options(SceneOptions {
            is_scalable: false,
            is_draggable: false,
            ..SceneOptions::default()
        });
        wheel(&ui, 50.0, 50.0, (0.0, -1.0));
        drag(&ui, (50.0, 50.0), (90.0, 50.0));
        assert_eq!(own.camera(), still);
    }

    #[test]
    fn a_camera_glides_to_where_it_should_be() {
        let bench = Bench::new();
        let (element, ui) = scene(&bench, &[[0, 0, 0]]);
        let own = of::<Scene>(&element);
        look(own, 0.0, 0.0, false);
        assert!(own.glide_to(100.0, 50.0, 10));
        assert!(!own.glide_to(0.0, 0.0, 10), "it is on its way");
        for _ in 0..5 {
            ui.tick();
        }
        own.advance(0.0);
        assert_eq!((own.camera().yaw, own.camera().pitch), (75.0, 37.5));
        for _ in 0..5 {
            ui.tick();
        }
        own.advance(0.5);
        assert_eq!((own.camera().yaw, own.camera().pitch), (100.0, 50.0));
        look(own, 0.0, 0.0, false);
        own.advance(0.0);
        assert_eq!(own.camera().yaw, 0.0, "it is there");
        assert!(own.glide_to(1.0, 1.0, 0));
        own.advance(1.0);
        assert_eq!(own.camera().yaw, 1.0);
    }

    #[test]
    fn only_what_is_shown_is_there() {
        let bench = Bench::new();
        let (element, _ui) = scene(&bench, &[[0, 0, 0], [0, 5, 0]]);
        let own = of::<Scene>(&element);
        assert_eq!(own.blocks().len(), 2);
        let level = own.level();
        // One of these is air.
        own.show([BlockPos::ZERO, BlockPos::new(3, 0, 0)], false);
        let stone = BlockState::of("minecraft:stone");
        assert_eq!(own.blocks(), [(BlockPos::ZERO, stone)]);
        let hidden = level.borrow().block_state(BlockPos::new(0, 5, 0));
        assert_eq!(hidden, BlockState::default());
        look(own, 180.0, 0.0, true);
        assert_eq!(own.face_at(Vec2::splat(50.0)).unwrap().pos, BlockPos::ZERO);

        own.show([], true);
        assert_eq!((own.blocks(), own.camera().center), (vec![], Vec3::ZERO));
        assert_eq!(own.face_at(Vec2::splat(50.0)), None);
        let bare = bench.tools.element(Scene::new(&bench.tools));
        assert_eq!(of::<Scene>(&bare).face_at(Vec2::ZERO), None);
        assert!(!of::<Scene>(&bare).glide_to(0.0, 0.0, 1));
    }
}
