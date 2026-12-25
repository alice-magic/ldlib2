//! `editor.ui.sceneeditor` — a scene to fly through, with things in it that can be clicked and moved.
//!
//! | File | Java |
//! |---|---|
//! | here | `SceneEditor` |
//! | [`objects`] | `sceneobject/`, `BlockModelObject`, `ScenePicking` |
//! | [`gizmo`] | `TransformGizmo`, `GizmoView` |
//! | [`shapes`] | `RenderBufferUtils`, as far as those need it |
//!
//! # Over the scene there is
//!
//! [`SceneEditor`] has a [`Scene`] and no second camera, level or way to pick a block. Looking around is
//! another [`SceneCamera`](crate::gui::ui::elements::scene::SceneCamera) for it, whose eye stays where it is,
//! and flying is one that is somewhere else. What the pointer is on is a [ray](SceneEditor::mouse_ray) of
//! that camera, up to the [block](Scene::hit_at) it meets.
//!
//! Java reads the depth of the pixel under the pointer for that, so there is no ray where nothing was drawn,
//! and none at all in an empty world. Here there always is one, and the gizmo works in both.
//!
//! # Drawing
//!
//! Whoever draws the blocks of the scene draws [`SceneEditor::items`] after them. What is written at the
//! pointer is an element.
//!
//! # Deviations
//!
//! - Flying goes by the clock: so many blocks a tick. In Java it is so many a frame, times how far that is
//!   into its tick, so it is faster on a faster machine.
//! - The keys are heard, and not looked up in every frame. They are for whoever has the focus, which a press
//!   in the scene gives to this.
//! - `onMouseRelease` is told after a click that something wanted. In Java it is, too, after one nothing did.
//! - `setScreenTips` is seen. In Java the element for it is never added, by a line that is commented out.

pub mod gizmo;
pub mod objects;
pub mod shapes;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

use glam::{Vec2, Vec3};
use serde_json::Value;
use taffy::{FlexDirection, Position};
use uuid::Uuid;

use self::gizmo::{GizmoView, Mode, Space, Target, TransformGizmo};
use self::objects::{SceneObject, SceneObjects};
use self::shapes::SceneItem;
use crate::gui::ui::elements::controls::Toggle;
use crate::gui::ui::elements::scene::{Scene, SceneCamera, SceneOptions};
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::widget::{Drag, EventKind, UIElement, UIEvent, Widget};
use crate::math::Ray;
use crate::syncdata::Subscription;

const FULL: Length = Length::Percent(100.0);
/// How far up and down one can look, in degrees.
const MAX_PITCH: f32 = 89.5;
/// `moveSpeed`, in blocks a tick: at first, a notch of the wheel, and between what.
const SPEED: f32 = 0.1;
const SPEED_STEP: f32 = 0.01;
const SPEEDS: (f32, f32) = (0.02, 10.0);
/// How much faster it is with shift.
const HURRY: f32 = 5.0;
/// `tipsDuration` — how long a tip is there, in ticks.
const TIP_TICKS: u32 = 20;
/// Where a text at the pointer is, from there.
const TIP_OFFSET: Vec2 = Vec2::new(8.0, -12.0);
const TICKS_PER_SECOND: f32 = 20.0;
/// After a frame that took longer than this, in ticks, it goes on as if it had not.
const LONGEST_FRAME: f32 = 10.0;

/// The keys to fly with, and which way each goes: right, up and forward.
const KEYS: [(char, Vec3); 6] = [
    ('W', Vec3::Z),
    ('S', Vec3::NEG_Z),
    ('A', Vec3::NEG_X),
    ('D', Vec3::X),
    ('E', Vec3::Y),
    ('Q', Vec3::NEG_Y),
];

/// `SCENE_OBJECT_DRAGGING` and `CAMERA_MOVING`.
#[derive(Clone, Copy, PartialEq)]
enum SceneDrag {
    Object,
    Camera,
}

/// `onDragStart`, `onTransformChanged` and `onDragEnd` of the gizmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoEvent {
    /// A handle was grabbed. The target is as it was.
    Started,
    /// The target is somewhere else.
    Changed,
    /// The handle was let go, or it is about something else now.
    Finished,
    /// The drag was called off, and the target is as it was.
    Cancelled,
}

type GizmoListener = Rc<dyn Fn(GizmoEvent)>;

/// `SceneEditor`. A widget.
pub struct SceneEditor {
    own: Own,
    /// `topBar`.
    pub top_bar: UIElement,
    /// `scene`, a [`Scene`].
    pub scene: UIElement,
    /// `gizmoBar`.
    pub gizmo_bar: UIElement,
    /// `screenTips`, and what a drag says about itself.
    pub tips: UIElement,
    /// The toggle of each mode, and the one for the space.
    toggles: Vec<(Option<Mode>, UIElement)>,
    objects: RefCell<SceneObjects>,
    gizmo: RefCell<TransformGizmo>,
    on_gizmo: RefCell<Option<GizmoListener>>,
    /// `isCameraMoving`.
    is_flying: Cell<bool>,
    held: RefCell<BTreeSet<i32>>,
    speed: Cell<f32>,
    tip_left: Cell<u32>,
    last_frame: Cell<Option<Instant>>,
    frames: RefCell<Option<Subscription>>,
}

impl SceneEditor {
    /// `new SceneEditor()`.
    pub fn new(kit: &Toolkit) -> Self {
        let top_bar = kit.part("__ui-editor-view_header__");
        let layout = top_bar.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(1.0);
        layout.width(FULL).height(16.0).padding_all(1.0);
        top_bar.style().set_background(texture(skin::RECT_SOLID));
        // It is as wide as the view, and may be narrower than what is in it.
        top_bar.style().set_overflow_visible(false);

        let scene = kit.element(Scene::new(kit));
        scene.layout().width(FULL).flex(Some(1.0));
        if let Some(scene) = scene.widget::<Scene>() {
            scene.set_options(SceneOptions {
                marks_faces: false,
                marks_selected: false,
                ..scene.options()
            });
        }

        let gizmo_bar = kit.part("__editor-gizmo-bar__");
        let layout = gizmo_bar.layout();
        layout.position_type(Position::Absolute).top(18.0);
        layout.width(20.0).padding_all(3.0).gap_all(1.0);
        gizmo_bar.style().set_background(texture(skin::BORDER));
        gizmo_bar.set_active(false);
        let toggles = [
            (
                Some(Mode::Translate),
                "transform_translate",
                "transform_translate",
            ),
            (Some(Mode::Rotate), "transform_rotate", "transform_rotate"),
            (Some(Mode::Scale), "transform_scale", "transform_scale"),
            (None, "local", "global"),
        ];
        let toggles = toggles
            .map(|(mode, off, on)| (mode, gizmo_toggle(kit, off, on)))
            .to_vec();
        for (mode, toggle) in &toggles {
            if mode.is_none() {
                toggle
                    .style()
                    .set_tooltips(vec!["editor.gizmo.space".to_owned()]);
            }
            gizmo_bar.add_child(toggle);
        }

        let tips = kit.element(TextElement::label(kit));
        tips.layout().position_type(Position::Absolute);
        tips.style().set(P::ADAPTIVE_WIDTH, true);
        tips.style().lss("text-color", "#ffffff00");
        tips.style().set_z_index(1);
        tips.set_allow_hit_test(false);
        set_displayed(&tips, false);
        let own = Self {
            own: Own::default(),
            top_bar,
            scene,
            gizmo_bar,
            tips,
            toggles,
            objects: RefCell::default(),
            gizmo: RefCell::default(),
            on_gizmo: RefCell::default(),
            is_flying: Cell::new(false),
            held: RefCell::default(),
            speed: Cell::new(SPEED),
            tip_left: Cell::new(0),
            last_frame: Cell::new(None),
            frames: RefCell::default(),
        };
        own.add_projection(kit);
        own
    }

    /// `initTopBar` — whether what is farther away is smaller.
    fn add_projection(&self, kit: &Toolkit) {
        let element = kit.element(Selector::new(kit));
        element.add_class("__ui-editor-view_header-projection-mode__");
        element.layout().width(50.0);
        element
            .style()
            .set_tooltips(vec!["editor.camera.mode".to_owned()]);
        if let Some(selector) = element.widget::<Selector>() {
            let kit = kit.clone();
            selector.set_row(move |is_ortho| {
                kit.text_row(match is_ortho {
                    Value::Bool(true) => "editor.camera.ortho",
                    Value::Bool(false) => "editor.camera.perspective",
                    _ => "---",
                })
            });
            selector.set_candidates([true, false].map(Value::from));
            selector.set_value(Value::from(self.camera().is_ortho), false);
            let scene = self.scene.downgrade();
            selector.on_change(move |is_ortho| {
                let scene = scene.upgrade();
                if let Some(scene) = scene.as_ref().and_then(UIElement::widget::<Scene>) {
                    scene.set_camera(SceneCamera {
                        is_ortho: *is_ortho == Value::Bool(true),
                        ..scene.camera()
                    });
                }
            });
        }
        self.top_bar.add_child(&element);
    }

    // ---- what is in it ----

    /// The [`Scene`] it is over.
    pub fn view(&self) -> Option<&Scene> {
        self.scene.widget()
    }

    fn camera(&self) -> SceneCamera {
        self.view().map(Scene::camera).unwrap_or_default()
    }

    fn set_camera(&self, camera: SceneCamera) {
        if let Some(scene) = self.view() {
            scene.set_camera(camera);
        }
    }

    /// `getAllSceneObjects`. A copy, with the same objects in it.
    pub fn objects(&self) -> SceneObjects {
        self.objects.borrow().clone()
    }

    /// `addSceneObject`: see [`SceneObjects::add`].
    pub fn add_objects(&self, added: impl IntoIterator<Item = Rc<dyn SceneObject>>) {
        let added: Vec<_> = added.into_iter().collect();
        self.objects.borrow_mut().add(added);
    }

    /// `removeSceneObject`, with what is under it. False when it is not there. What it is told of that may add
    /// and remove others.
    pub fn remove_object(&self, id: Uuid) -> bool {
        let gone = self.objects.borrow_mut().take(id);
        SceneObjects::end(&gone);
        !gone.is_empty()
    }

    /// `renderAfterWorld` — what to draw after the blocks: the objects, and the gizmo over all of it.
    pub fn items(&self) -> Vec<SceneItem> {
        let mut items = self.objects().draw();
        items.extend(self.gizmo.borrow().draw(&self.gizmo_view()));
        items
    }

    // ---- the gizmo ----

    /// `getTransformGizmo`. A copy.
    pub fn gizmo(&self) -> TransformGizmo {
        self.gizmo.borrow().clone()
    }

    /// Changes what the gizmo is like. A drag may end by that.
    pub fn edit_gizmo<R>(&self, edit: impl FnOnce(&mut TransformGizmo) -> R) -> R {
        let (was_dragging, result, is_dragging) = {
            let mut gizmo = self.gizmo.borrow_mut();
            let before = gizmo.is_dragging();
            (before, edit(&mut gizmo), gizmo.is_dragging())
        };
        self.refresh_bar();
        if was_dragging && !is_dragging {
            self.tell(GizmoEvent::Finished);
        }
        result
    }

    /// `setTransformGizmoTarget` — what the gizmo moves. With nothing to move it has no mode either.
    pub fn set_target(&self, target: Option<Target>) {
        self.gizmo_bar.set_active(target.is_some());
        self.edit_gizmo(|gizmo| {
            if target.is_none() {
                gizmo.set_mode(None);
            }
            gizmo.set_target(target);
        });
    }

    /// `enableTransformGizmo` and `disableTransformGizmo`.
    pub fn set_gizmo_enabled(&self, is_enabled: bool) {
        set_displayed(&self.gizmo_bar, is_enabled);
        self.edit_gizmo(|gizmo| {
            gizmo.is_enabled = is_enabled;
            if !is_enabled {
                gizmo.finish();
            }
        });
    }

    /// `setOnDragStart`, `setOnTransformChanged` and `setOnDragEnd`.
    pub fn on_gizmo(&self, listener: impl Fn(GizmoEvent) + 'static) -> &Self {
        self.on_gizmo.replace(Some(Rc::new(listener)));
        self
    }

    fn tell(&self, event: GizmoEvent) {
        let listener = self.on_gizmo.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    /// Has the toggles say what the gizmo does.
    fn refresh_bar(&self) {
        let (mode, space) = {
            let gizmo = self.gizmo.borrow();
            (gizmo.mode(), gizmo.space())
        };
        for (own, element) in &self.toggles {
            let is_on = match own {
                Some(own) => mode == Some(*own),
                None => space == Space::Global,
            };
            if let Some(toggle) = element.widget::<Toggle>() {
                toggle.set_value(is_on, false);
            }
        }
    }

    fn on_toggle(&self, mode: Option<Mode>, is_on: bool) {
        self.edit_gizmo(|gizmo| match mode {
            Some(mode) => gizmo.set_mode(is_on.then_some(mode)),
            None => gizmo.set_space(if is_on { Space::Global } else { Space::Local }),
        });
    }

    // ---- the pointer ----

    /// How the gizmo is seen.
    pub fn gizmo_view(&self) -> GizmoView {
        GizmoView {
            camera: self.camera(),
            size: self.scene.content_size(),
        }
    }

    /// Where the pointer is, in the space the scene is laid out in.
    fn pointer(&self) -> Option<Vec2> {
        let ui = self.scene.ui()?;
        Some(self.scene.to_local(ui.pointer()))
    }

    /// `getMouseRay` — through the pointer, as far as anything can be. `None` outside of a UI.
    pub fn mouse_ray(&self) -> Option<Ray> {
        let at = self.pointer()? - self.scene.content_position();
        self.gizmo_view().ray(at)
    }

    /// The same up to the first block, for what is behind that cannot be clicked.
    fn ray_to_block(&self) -> Option<Ray> {
        let ray = self.mouse_ray()?;
        let hit = self.view()?.hit_at(self.pointer()?);
        Some(hit.map_or(ray, |hit| Ray::new(ray.start_pos, hit.location.as_vec3())))
    }

    /// `project` — where a point of the world is seen, in the space the scene is laid out in. `None` for one
    /// that is behind the eye, and for a scene without an area.
    pub fn project(&self, point: Vec3) -> Option<Vec2> {
        let GizmoView { camera, size } = self.gizmo_view();
        let seen = camera.projection(size) * camera.view() * point.extend(1.0);
        let is_seen = size.cmpgt(Vec2::ZERO).all() && seen.w > 0.0;
        let part = seen.truncate().truncate() / seen.w * Vec2::new(0.5, -0.5) + 0.5;
        is_seen.then(|| self.scene.content_position() + part * size)
    }

    /// `setScreenTips` — says something for a second, at the pointer.
    pub fn show_tip(&self, tip: &str) {
        self.tip_left.set(TIP_TICKS);
        self.write_tip(Some(tip));
    }

    fn write_tip(&self, tip: Option<&str>) {
        set_displayed(&self.tips, tip.is_some());
        let (Some(tip), Some(own)) = (tip, self.own.get()) else {
            return;
        };
        if let Some(label) = self.tips.widget::<TextElement>() {
            label.set_text(Text::literal(tip));
        }
        if let Some(at) = self.pointer() {
            let at = at + TIP_OFFSET - own.position();
            self.tips.layout().left(at.x).top(at.y);
        }
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button == 1 && self.gizmo.borrow().is_dragging() {
            self.cancel_drag();
            event.stop_propagation();
            return;
        }
        if event.target != self.scene {
            return;
        }
        let drag = match event.button {
            0 => {
                // The gizmo first, for it is over everything.
                let view = self.gizmo_view();
                let ray = self.mouse_ray();
                let is_grabbed = ray.is_some_and(|ray| self.gizmo.borrow_mut().begin(&view, &ray));
                if is_grabbed {
                    self.tell(GizmoEvent::Started);
                }
                let is_clicked = || {
                    self.ray_to_block()
                        .is_some_and(|ray| self.objects().click(&ray))
                };
                if !is_grabbed && !is_clicked() {
                    return;
                }
                SceneDrag::Object
            }
            1 => {
                self.is_flying.set(true);
                SceneDrag::Camera
            }
            _ => return,
        };
        event
            .current
            .start_drag(Drag::new(drag, Texture::default()));
        event.stop_propagation();
    }

    /// `cancelDrag` — puts the target back.
    fn cancel_drag(&self) {
        let (target, change) = {
            let mut gizmo = self.gizmo.borrow_mut();
            (gizmo.target().cloned(), gizmo.cancel())
        };
        if let Some((target, change)) = target.zip(change) {
            change.apply(&target);
            self.write_tip(None);
            self.tell(GizmoEvent::Changed);
            self.tell(GizmoEvent::Cancelled);
        }
    }

    /// `onMouseDrag`.
    fn on_drag(&self, event: &mut UIEvent) {
        match event.drag.as_ref().and_then(Drag::object::<SceneDrag>) {
            Some(SceneDrag::Object) => {
                let Some(ray) = self.mouse_ray() else {
                    return;
                };
                for object in self.objects().walk() {
                    object.on_drag(&ray);
                }
                self.drag_gizmo(&ray, event.modifiers.ctrl);
            }
            Some(SceneDrag::Camera) => self.look(event.current.to_local_distance(event.delta)),
            None => {}
        }
    }

    fn drag_gizmo(&self, ray: &Ray, is_snapping: bool) {
        let view = self.gizmo_view();
        let (target, change, readout) = {
            let mut gizmo = self.gizmo.borrow_mut();
            let change = gizmo.drag(&view, ray, is_snapping);
            let readout = gizmo.readout().map(str::to_owned);
            (gizmo.target().cloned(), change, readout)
        };
        // Nothing is borrowed any more, for the target has listeners.
        if let Some((target, change)) = target.zip(change) {
            change.apply(&target);
            self.write_tip(readout.as_deref());
            self.tell(GizmoEvent::Changed);
        }
    }

    /// `onDragEnd` and `onMouseUp`.
    fn on_drag_end(&self, event: &mut UIEvent) {
        match event.drag.as_ref().and_then(Drag::object::<SceneDrag>) {
            Some(SceneDrag::Object) => {
                if let Some(ray) = self.mouse_ray() {
                    for object in self.objects().walk() {
                        object.on_release(&ray);
                    }
                }
                if self.gizmo.borrow_mut().finish() {
                    self.write_tip(None);
                    self.tell(GizmoEvent::Finished);
                }
            }
            Some(SceneDrag::Camera) => self.stop_flying(),
            None => {}
        }
    }

    // ---- flying ----

    /// `isCameraMoving` — whether the right button is held, and the keys fly.
    pub fn is_flying(&self) -> bool {
        self.is_flying.get()
    }

    fn stop_flying(&self) {
        self.is_flying.set(false);
        self.held.borrow_mut().clear();
    }

    /// Turns the head, by so many pixels. The eye stays where it is.
    fn look(&self, by: Vec2) {
        let camera = self.camera();
        let eye = camera.eye();
        let turned = SceneCamera {
            yaw: (camera.yaw + by.x).rem_euclid(360.0),
            pitch: (camera.pitch + by.y).clamp(-MAX_PITCH, MAX_PITCH),
            ..camera
        };
        self.set_camera(SceneCamera {
            center: turned.center + eye - turned.eye(),
            ..turned
        });
    }

    /// `drawBackgroundAdditional` — goes where the keys that are held say, for so many ticks.
    fn fly(&self, ticks: f32, is_hurrying: bool) {
        let held = self.held.borrow().clone();
        let ways = KEYS.iter().filter(|(key, _)| held.contains(&(*key as i32)));
        let way: Vec3 = ways.map(|(_, way)| *way).sum();
        if !self.is_flying.get() || way == Vec3::ZERO {
            return;
        }
        let camera = self.camera();
        let forward = (camera.center - camera.eye()).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        let speed = self.speed.get() * ticks * if is_hurrying { HURRY } else { 1.0 };
        let by = (right * way.x + up * way.y + forward * way.z) * speed;
        self.set_camera(SceneCamera {
            center: camera.center + by,
            ..camera
        });
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        if !self.is_flying.get() {
            return;
        }
        let step = if event.delta.y > 0.0 {
            SPEED_STEP
        } else {
            -SPEED_STEP
        };
        self.speed
            .set((self.speed.get() + step).clamp(SPEEDS.0, SPEEDS.1));
        self.show_tip(&format!("Move Speed: x{:.2}", self.speed.get()));
        event.stop_propagation();
    }

    fn on_key(&self, event: &mut UIEvent) {
        let is_one = KEYS.iter().any(|(key, _)| *key as i32 == event.key_code);
        if !is_one {
            return;
        }
        if event.kind == EventKind::KeyUp {
            self.held.borrow_mut().remove(&event.key_code);
        } else if self.is_flying.get() {
            self.held.borrow_mut().insert(event.key_code);
            // Whatever shortcut it is otherwise.
            event.stop_propagation();
        }
    }

    // ---- time ----

    fn on_tick(&self) {
        for object in self.objects().walk() {
            object.on_tick();
        }
        let left = self.tip_left.get();
        self.tip_left.set(left.saturating_sub(1));
        if left == 1 && !self.gizmo.borrow().is_dragging() {
            self.write_tip(None);
        }
    }

    fn on_frame(&self, now: Instant) {
        let last = self.last_frame.replace(Some(now)).unwrap_or(now);
        let ticks = now.saturating_duration_since(last).as_secs_f32() * TICKS_PER_SECOND;
        let ticks = ticks.min(LONGEST_FRAME);
        let is_hurrying = self.held.borrow().contains(&HURRY_KEY);
        self.fly(ticks, is_hurrying);
        for object in self.objects().walk() {
            object.on_frame(ticks);
        }
        let ray = self.mouse_ray().filter(|_| self.scene.is_hovered());
        let view = self.gizmo_view();
        let mut gizmo = self.gizmo.borrow_mut();
        if !gizmo.is_dragging() {
            gizmo.hover(&view, ray.as_ref());
        }
    }

    /// It is in another UI now, or in none.
    fn on_ui_changed(&self) {
        if let Some(mut frames) = self.frames.take() {
            frames.unsubscribe();
        }
        self.last_frame.set(None);
        self.stop_flying();
        let Some(own) = self.own.get() else {
            return;
        };
        let weak = own.downgrade();
        let frames = own.ui().map(|ui| {
            ui.on_frame(move |now| {
                let own = weak.upgrade();
                if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    editor.on_frame(now);
                }
            })
        });
        self.frames.replace(frames);
    }
}

/// `GLFW_KEY_LEFT_SHIFT`.
const HURRY_KEY: i32 = 340;

/// `createTransformToggle` and `createSpaceToggle` — a square with a picture for off and one for on.
fn gizmo_toggle(kit: &Toolkit, off: &str, on: &str) -> UIElement {
    let element = kit.element(Toggle::new(kit));
    element.add_class("__editor-gizmo-bar-toggle__");
    let layout = element.layout();
    layout.width(FULL).height(14.0).padding_all(0.0);
    if let Some(toggle) = element.widget::<Toggle>() {
        toggle.show_text(false);
        toggle.button.layout().width(FULL).height(FULL);
        let style = toggle.button.style();
        style.set(P::BASE_BACKGROUND, Texture::default());
        style.set(P::HOVER_BACKGROUND, texture(skin::T_BLUE));
    }
    element.style().set(P::UNMARK_BACKGROUND, icon(off));
    // The same over blue. A picture of two is made of their names.
    let lit = Texture {
        color: Some(0xff48_52ff_u32 as i32),
        ..icon(on)
    };
    element.style().set(P::MARK_BACKGROUND, lit);
    element
}

impl Widget for SceneEditor {
    fn element_name(&self) -> &str {
        "scene-editor"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.set_focusable(true);
        for part in [&self.top_bar, &self.scene, &self.gizmo_bar, &self.tips] {
            element.add_child(part);
        }
        for (mode, toggle) in &self.toggles {
            let (own, mode) = (element.downgrade(), *mode);
            if let Some(toggle) = toggle.widget::<Toggle>() {
                toggle.on_change(move |is_on| {
                    let own = own.upgrade();
                    if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                        editor.on_toggle(mode, *is_on);
                    }
                });
            }
        }
        element.on_capture(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on_capture(EventKind::MouseWheel, method(element, Self::on_wheel));
        element.on(EventKind::DragSourceUpdate, method(element, Self::on_drag));
        element.on(EventKind::DragEnd, method(element, Self::on_drag_end));
        for kind in [EventKind::KeyDown, EventKind::KeyUp] {
            element.on(
                kind,
                method(element, |own: &Self, event| {
                    if event.key_code == HURRY_KEY {
                        let mut held = own.held.borrow_mut();
                        if event.kind == EventKind::KeyDown {
                            held.insert(HURRY_KEY);
                        } else {
                            held.remove(&HURRY_KEY);
                        }
                        return;
                    }
                    own.on_key(event);
                }),
            );
        }
        // Whoever has the focus hears that a key goes up.
        element.on_capture(
            EventKind::Blur,
            method(element, |own: &Self, _| own.held.borrow_mut().clear()),
        );
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.on_tick()),
        );
        element.on(
            EventKind::UiChanged,
            method(element, |own: &Self, _| own.on_ui_changed()),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::objects::BlockObject;
    use super::objects::tests::Named;
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, of};
    use crate::gui::ui::widget::ModularUI;
    use crate::math::{ITransform, Transform};
    use crate::utils::data::{BlockPos, BlockState};
    use crate::utils::virtual_level::VirtualLevel;

    struct Fixture {
        element: UIElement,
        ui: ModularUI,
        start: Instant,
        heard: Rc<RefCell<Vec<GizmoEvent>>>,
        _bench: Bench,
    }

    impl Fixture {
        /// An editor of 300 by 216 over an empty world, that looks at the origin from 10 away.
        fn new() -> Self {
            let bench = Bench::new();
            let element = bench.tools.element(SceneEditor::new(&bench.tools));
            element.layout().width(FULL).height(FULL);
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            root.add_child(&element);
            let ui = bench.kit.run(&root, 300, 216, "");
            let own = Self {
                element,
                ui,
                start: Instant::now(),
                heard: Rc::default(),
                _bench: bench,
            };
            own.look_from(70.0, 25.0, false);
            let heard = Rc::clone(&own.heard);
            own.editor()
                .on_gizmo(move |event| heard.borrow_mut().push(event));
            own
        }

        fn editor(&self) -> &SceneEditor {
            of(&self.element)
        }

        fn look_from(&self, yaw: f32, pitch: f32, is_ortho: bool) {
            self.editor().set_camera(SceneCamera {
                center: Vec3::ZERO,
                yaw,
                pitch,
                zoom: 10.0,
                range: 1.0,
                is_ortho,
            });
        }

        fn point_at(&self, point: Vec3) -> Vec2 {
            let at = self.editor().project(point).expect("in front of the eye");
            self.ui.mouse_moved(at);
            at
        }

        fn release(&self, button: i32) {
            self.ui
                .mouse_released(self.ui.pointer(), button, self.start);
        }

        fn frame(&self, ticks: f32) {
            self.ui
                .frame(self.start + Duration::from_secs_f32(ticks / TICKS_PER_SECOND));
        }

        fn tip(&self) -> Option<String> {
            self.ui.settle();
            let tips = &self.editor().tips;
            let text = of::<TextElement>(tips).value();
            tips.is_displayed().then(|| text.0[0].content.clone())
        }
    }

    #[test]
    fn an_empty_world_can_be_looked_at_and_worked_in() {
        let test = Fixture::new();
        let editor = test.editor();
        assert!(test.ui.settle());
        test.ui.tick();
        test.frame(0.0);
        assert!(editor.items().is_empty() && editor.objects().all().is_empty());
        assert_eq!(editor.scene.size(), Vec2::new(300.0, 200.0));
        // A click is for nobody, and turns the scene as it does without an editor.
        let at = test.point_at(Vec3::ZERO);
        assert_eq!(editor.view().unwrap().hovered(), None);
        test.ui.mouse_pressed(at, 0);
        let before = editor.camera();
        test.ui.mouse_moved(at + 10.0);
        assert_ne!(editor.camera().yaw, before.yaw);
        assert_eq!(editor.camera().center, Vec3::ZERO);
        test.release(0);
        assert!(!editor.gizmo_bar.is_active() && test.heard.borrow().is_empty());

        // Something can be put into it, and moved, with no block anywhere.
        test.look_from(70.0, 25.0, false);
        let target = Transform::new();
        editor.set_target(Some(target.clone()));
        editor.edit_gizmo(|gizmo| gizmo.set_mode(Some(Mode::Translate)));
        let unit = editor.gizmo().scale(&editor.gizmo_view());
        let at = test.point_at(Vec3::X * unit * 0.9);
        test.ui.mouse_pressed(at, 0);
        test.point_at(Vec3::X * (unit * 0.9 + 2.0));
        let position = target.borrow().position();
        assert!(position.abs_diff_eq(Vec3::X * 2.0, 0.05), "{position}");
        assert!(test.tip().is_some_and(|tip| tip.ends_with(", 0.00, 0.00")));
        assert_eq!(editor.camera().yaw, 70.0, "the scene stays");
        test.release(0);
        let expected = [
            GizmoEvent::Started,
            GizmoEvent::Changed,
            GizmoEvent::Finished,
        ];
        assert_eq!((test.heard.take(), test.tip()), (expected.to_vec(), None));

        let weak = test.element.downgrade();
        drop(test);
        assert!(weak.upgrade().is_none(), "it does not hold itself");
        // And without a UI there is nothing to point at.
        let bench = Bench::new();
        let bare = bench.tools.element(SceneEditor::new(&bench.tools));
        let bare = of::<SceneEditor>(&bare);
        assert!(bare.mouse_ray().is_none() && bare.project(Vec3::ZERO).is_none());
    }

    #[test]
    fn a_drag_is_called_off_with_the_other_button() {
        let test = Fixture::new();
        let editor = test.editor();
        let target = Transform::new();
        target.borrow_mut().set_position(Vec3::Y);
        // It is told while it changes, and may look at the editor.
        let weak = test.element.downgrade();
        target.borrow_mut().set_on_change(Box::new(move || {
            let element = weak.upgrade().unwrap();
            assert!(of::<SceneEditor>(&element).gizmo().is_active());
        }));
        editor.set_target(Some(target.clone()));
        editor.edit_gizmo(|gizmo| gizmo.set_mode(Some(Mode::Translate)));
        let unit = editor.gizmo().scale(&editor.gizmo_view());
        let grab = Vec3::Y * (1.0 + unit * 0.9);
        let at = test.point_at(grab);
        test.frame(1.0);
        assert_eq!(editor.gizmo().handle(), Some(gizmo::Handle::Axis(1)));
        test.ui.mouse_pressed(at, 0);
        test.ui.set_modifiers(CTRL);
        test.point_at(grab + Vec3::Y * 1.1);
        assert_eq!(target.borrow().position(), Vec3::Y * 2.0, "in steps");
        test.ui.mouse_pressed(test.ui.pointer(), 1);
        assert_eq!(target.borrow().position(), Vec3::Y);
        assert!(!editor.is_flying() && test.tip().is_none());
        assert_eq!(test.heard.borrow().last(), Some(&GizmoEvent::Cancelled));
        test.release(0);
        assert_eq!(
            test.heard
                .borrow()
                .iter()
                .filter(|e| **e == GizmoEvent::Finished)
                .count(),
            0
        );

        // So it is when the target goes.
        test.ui.set_modifiers(NONE);
        let at = test.point_at(grab);
        test.ui.mouse_pressed(at, 0);
        editor.set_target(None);
        assert_eq!(test.heard.borrow().last(), Some(&GizmoEvent::Finished));
        assert_eq!((editor.gizmo().mode(), editor.items().len()), (None, 0));
        test.release(0);
    }

    #[test]
    fn a_click_is_for_what_is_seen_there() {
        let test = Fixture::new();
        let editor = test.editor();
        test.look_from(0.0, 0.0, false);
        let log = Rc::default();
        let near = Named::new("near", 3.0, true, &log);
        let far = Named::new("far", -3.0, true, &log);
        editor.add_objects([far as Rc<dyn SceneObject>, near.clone()]);
        let at = test.point_at(Vec3::ZERO);
        test.ui.mouse_pressed(at, 0);
        test.ui.mouse_moved(at + 3.0);
        test.release(0);
        let heard = [
            "near",
            "drag far",
            "drag near",
            "release far",
            "release near",
        ];
        assert_eq!(log.take(), heard);
        assert_eq!(editor.camera().yaw, 0.0);

        // A block in front of them is what is clicked.
        let level = Rc::new(RefCell::new(VirtualLevel::new()));
        let pos = BlockPos::new(5, 0, 0);
        level
            .borrow_mut()
            .set_block(pos, BlockState::of("minecraft:stone"));
        let scene = editor.view().unwrap();
        scene.set_level(&level).show([pos], false);
        test.look_from(0.0, 0.0, false);
        let at = test.point_at(Vec3::new(5.0, 0.5, 0.5));
        assert!(scene.hovered().is_some());
        test.ui.mouse_pressed(at, 0);
        test.release(0);
        assert_eq!(log.take(), [""; 0]);
        let id = near.transform_id();
        assert!(editor.remove_object(id));
        assert_eq!(log.take(), ["removed near"]);
        let block = Rc::new(BlockObject::new(BlockState::of("minecraft:dirt")));
        editor.add_objects([block as Rc<dyn SceneObject>]);
        assert_eq!(editor.items().len(), 1);
    }

    /// Takes another object along when it goes.
    struct Linked(
        crate::math::transform::TransformRef,
        crate::gui::ui::widget::WeakUIElement,
        Uuid,
    );

    impl SceneObject for Linked {
        fn transform(&self) -> &crate::math::transform::TransformRef {
            &self.0
        }

        fn on_removed(&self) {
            let element = self.1.upgrade().unwrap();
            assert!(of::<SceneEditor>(&element).remove_object(self.2));
        }
    }

    #[test]
    fn an_object_may_take_another_out_when_it_goes() {
        let test = Fixture::new();
        let editor = test.editor();
        let other = Rc::new(BlockObject::new(BlockState::of("minecraft:dirt")));
        let id = other.transform().borrow().id;
        let linked = Linked(Transform::new(), test.element.downgrade(), id);
        let own = linked.0.borrow().id;
        editor.add_objects([other as Rc<dyn SceneObject>, Rc::new(linked)]);
        assert!(editor.remove_object(own) && !editor.remove_object(id));
        assert!(editor.objects().all().is_empty());
    }

    #[test]
    fn the_right_button_flies() {
        let test = Fixture::new();
        let editor = test.editor();
        test.look_from(90.0, 0.0, false);
        test.frame(0.0);
        // Not before it is held.
        test.element.focus();
        test.ui.key_pressed('W' as i32, 0, NONE);
        test.frame(2.0);
        assert_eq!(editor.camera().center, Vec3::ZERO);
        let at = test.point_at(Vec3::ZERO);
        test.ui.mouse_pressed(at, 1);
        assert!(editor.is_flying());
        let eye = editor.camera().eye();
        test.ui.mouse_moved(at + Vec2::new(90.0, 0.0));
        assert!(
            editor.camera().eye().abs_diff_eq(eye, 1e-4),
            "the eye stays"
        );
        assert_eq!(editor.camera().yaw, 180.0);
        test.ui.mouse_moved(at + Vec2::new(90.0, 5000.0));
        assert_eq!(editor.camera().pitch, MAX_PITCH);
        test.ui
            .mouse_moved(at + Vec2::new(90.0, 5000.0 - MAX_PITCH));
        assert!(editor.camera().eye().abs_diff_eq(eye, 1e-3) && editor.camera().pitch.abs() < 1e-3);

        // It looks to the east from there.
        let ticks = Cell::new(2.0);
        let fly = |keys: &str, for_ticks: f32| {
            keys.chars().for_each(|key| {
                test.ui.key_pressed(key as i32, 0, NONE);
            });
            let before = editor.camera().eye();
            ticks.set(ticks.get() + for_ticks);
            test.frame(ticks.get());
            keys.chars().for_each(|key| {
                test.ui.key_released(key as i32, 0, NONE);
            });
            editor.camera().eye() - before
        };
        for (keys, way) in [
            ("W", Vec3::X),
            ("S", -Vec3::X),
            ("D", Vec3::Z),
            ("A", -Vec3::Z),
            ("E", Vec3::Y),
            ("WS", Vec3::ZERO),
            ("QD", Vec3::Z - Vec3::Y),
        ] {
            let moved = fly(keys, 4.0);
            assert!(moved.abs_diff_eq(way * 4.0 * SPEED, 1e-2), "{keys} {moved}");
        }
        test.ui.mouse_scrolled(at, Vec2::Y);
        assert_eq!(test.tip().as_deref(), Some("Move Speed: x0.11"));
        assert!(fly("W", 1.0).x > SPEED);
        assert!(
            fly("W", 9000.0).x < 2.0 * LONGEST_FRAME * SPEED,
            "one long frame is no leap"
        );
        for _ in 0..TIP_TICKS {
            test.ui.tick();
        }
        assert_eq!(test.tip(), None);
        test.ui.key_pressed('W' as i32, 0, NONE);
        test.release(1);
        assert!(!editor.is_flying());
        assert_eq!(fly("D", 1.0), Vec3::ZERO);
    }

    #[test]
    fn the_bar_says_what_the_gizmo_does() {
        let test = Fixture::new();
        let editor = test.editor();
        editor.set_target(Some(Transform::new()));
        let press = |index: usize| {
            test.ui.settle();
            let toggle = &editor.toggles[index].1;
            let at = toggle.position() + toggle.size() / 2.0;
            crate::gui::ui::elements::fixture::click(&test.ui, at.x, at.y);
        };
        let on = || {
            let toggles = editor.toggles.iter();
            let on = toggles.map(|(_, toggle)| of::<Toggle>(toggle).value());
            on.collect::<Vec<_>>()
        };
        press(1);
        assert_eq!(
            (editor.gizmo().mode(), on()),
            (Some(Mode::Rotate), vec![false, true, false, false])
        );
        press(2);
        press(3);
        assert_eq!(on(), [false, false, true, true]);
        assert_eq!(
            (editor.gizmo().mode(), editor.gizmo().space()),
            (Some(Mode::Scale), Space::Global)
        );
        assert!(!editor.items().is_empty());
        press(2);
        assert_eq!((editor.gizmo().mode(), editor.items().len()), (None, 0));
        editor.edit_gizmo(|gizmo| gizmo.set_mode(Some(Mode::Translate)));
        assert_eq!(on(), [true, false, false, true]);
        editor.set_gizmo_enabled(false);
        test.ui.settle();
        assert!(editor.items().is_empty() && !editor.gizmo_bar.is_displayed());
        editor.set_gizmo_enabled(true);
        editor.set_target(None);
        press(0);
        assert_eq!(
            on(),
            [false, false, false, true],
            "there is nothing to move"
        );
    }

    #[test]
    fn a_scene_without_perspective_is_worked_in_as_well() {
        let test = Fixture::new();
        let editor = test.editor();
        let selector = test.ui.select("selector").remove(0);
        of::<Selector>(&selector).set_value(Value::from(true), true);
        assert!(editor.camera().is_ortho);
        let target = Transform::new();
        editor.set_target(Some(target.clone()));
        editor.edit_gizmo(|gizmo| gizmo.set_mode(Some(Mode::Translate)));
        let unit = editor.gizmo().scale(&editor.gizmo_view());
        let at = test.point_at(Vec3::Z * unit * 0.9);
        test.ui.mouse_pressed(at, 0);
        test.point_at(Vec3::Z * (unit * 0.9 + 1.0));
        test.release(0);
        let position = target.borrow().position();
        assert!(position.abs_diff_eq(Vec3::Z, 0.05), "{position}");
    }
}
