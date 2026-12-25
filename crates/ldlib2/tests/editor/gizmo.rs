//! `GizmoRotateScenario`, `GizmoScaleScenario`, `GizmoTranslateScenario` and `SceneCompileCancelScenario` — the
//! handles in a scene, with a mouse.
//!
//! A handle is a shape in the world, and has no element. So a point of it is worked out there, and the scene
//! says where on the screen that is. Java has `SceneAiming` for the second, for its own is only right while a
//! frame is drawn.
//!
//! `FboSceneReleaseScenario` is about which framebuffer is bound, and there is none.

use std::f32::consts::{FRAC_PI_2, PI};
use std::rc::Rc;

use glam::{Quat, Vec2, Vec3};
use ldlib2::client::scene::{CompileStep, RenderLayer, SceneCompile};
use ldlib2::editor::ui::scene::SceneEditor;
use ldlib2::editor::ui::scene::gizmo::{
    AXIS_LENGTH, Handle, Mode, PLANE_CENTER, RING, SCREEN_RING, Space, Target, TransformGizmo,
};
use ldlib2::editor::ui::scene::objects::{BlockObject, SceneObject};
use ldlib2::gui::ui::elements::scene::SceneCamera;
use ldlib2::gui::ui::style::values::Length;
use ldlib2::gui::ui::widget::{Plain, UI, UIElement};
use ldlib2::math::ITransform;
use ldlib2::uitest::{Failure, InputEvent, TestContext};
use ldlib2::utils::data::{BlockPos, BlockState};

use crate::desk::{Done, of, scenario};

/// No axis is anywhere near edge-on.
const CAMERA: (f32, f32) = (35.0, 30.0);
const DRAG_ANGLE: f32 = 40.0 * PI / 180.0;
const DRAG_DISTANCE: f32 = 0.5;
/// Not a cube, so that multiplying and adding are two things.
const START_SCALE: Vec3 = Vec3::new(1.0, 2.0, 0.5);

/// A scene of 400 by 340 with a block in it that has the gizmo.
struct Bench {
    element: UIElement,
    target: Rc<BlockObject>,
}

impl Bench {
    fn open(t: &mut TestContext, mode: Mode) -> Result<Self, Failure> {
        let kit = t.stage.tools.clone();
        let element = kit.element(SceneEditor::new(&kit));
        element
            .layout()
            .width(Length::Percent(100.0))
            .height(Length::Percent(100.0));
        let root = kit.element(Plain);
        root.layout().width(400.0).height(340.0);
        root.add_child(&element);
        let target = Rc::new(BlockObject::new(BlockState::of("minecraft:stone")));
        target
            .transform()
            .borrow_mut()
            .set_position(Vec3::new(8.5, 65.5, -3.5));
        let bench = Self { element, target };
        let editor = bench.editor();
        editor.add_objects([Rc::clone(&bench.target) as Rc<dyn SceneObject>]);
        editor.set_target(Some(Rc::clone(bench.target.transform()) as Target));
        editor.edit_gizmo(|gizmo| {
            gizmo.set_mode(Some(mode));
            // On the world's axes, and so where they were once the target has turned.
            gizmo.set_space(Space::Global);
        });
        t.open("gizmo_scene", UI::new(root, Vec::new()))?;
        bench.look(bench.center(), false);
        t.frames(3)?;
        t.check("the gizmo is active", editor.gizmo().is_active());
        Ok(bench)
    }

    fn editor(&self) -> &SceneEditor {
        of(&self.element)
    }

    fn look(&self, center: Vec3, is_ortho: bool) {
        let (yaw, pitch) = CAMERA;
        let camera = SceneCamera {
            center,
            yaw,
            pitch,
            zoom: 5.0,
            range: 1.0,
            is_ortho,
        };
        self.editor().view().unwrap().set_camera(camera);
    }

    fn gizmo(&self) -> TransformGizmo {
        self.editor().gizmo()
    }

    /// How large the gizmo is in the world.
    fn unit(&self) -> f32 {
        self.gizmo().scale(&self.editor().gizmo_view())
    }

    fn screen_axis(&self) -> Vec3 {
        self.gizmo().screen_axis(&self.editor().gizmo_view())
    }

    fn diagonal(&self) -> Vec3 {
        TransformGizmo::screen_diagonal(&self.editor().gizmo_view()).normalize()
    }

    fn center(&self) -> Vec3 {
        self.target.transform().borrow().position()
    }

    fn rotation(&self) -> Quat {
        self.target.transform().borrow().rotation()
    }

    fn scale(&self) -> Vec3 {
        self.target.transform().borrow().local_scale()
    }

    fn set_scale(&self, scale: Vec3) {
        self.target.transform().borrow_mut().set_local_scale(scale);
    }

    /// `SceneAiming.require`.
    fn project(&self, point: Vec3) -> Vec2 {
        self.editor()
            .project(point)
            .expect("it is in front of the eye")
    }

    fn point_at(&self, t: &mut TestContext, point: Vec3) -> Done {
        t.deliver(InputEvent::Move(self.project(point)))?;
        t.frames(3)
    }

    fn press(&self, t: &mut TestContext, button: i32) -> Done {
        t.deliver(InputEvent::Press(button))?;
        t.frames(2)
    }

    fn release(&self, t: &mut TestContext, button: i32) -> Done {
        t.deliver(InputEvent::Release(button))?;
        t.frames(2)
    }

    /// Hovers one handle and checks that it is that.
    fn hover(&self, t: &mut TestContext, point: Vec3, handle: Option<Handle>) -> Done {
        self.point_at(t, point)?;
        t.check_equals("the handle there", handle, self.gizmo().handle());
        Ok(())
    }

    /// Takes a handle at one place and leaves it at another.
    fn drag(&self, t: &mut TestContext, from: Vec3, to: Vec3, handle: Handle) -> Done {
        self.hover(t, from, Some(handle))?;
        self.press(t, 0)?;
        t.check("it is dragged", self.gizmo().is_dragging());
        self.point_at(t, to)?;
        self.release(t, 0)?;
        t.check("until it is let go", !self.gizmo().is_dragging());
        Ok(())
    }

    /// So many units of the gizmo from its middle.
    fn away(&self, way: Vec3) -> Vec3 {
        self.center() + way * self.unit()
    }

    /// `circlePoint` — around `normal`, from `reference` on.
    fn on_circle(&self, normal: Vec3, reference: Vec3, angle: f32, radius: f32) -> Vec3 {
        let u = (reference - normal * reference.dot(normal)).normalize();
        let v = normal.cross(u).normalize();
        self.away((u * angle.cos() + v * angle.sin()) * radius)
    }

    /// `ringPoint` — of a ring, from the point nearest to the eye.
    fn on_ring(&self, axis: Vec3, angle: f32, radius: f32) -> Vec3 {
        let eye = self.editor().gizmo_view().camera.eye();
        self.on_circle(axis, eye - self.center(), angle, radius)
    }

    /// `screenRingPoint`.
    fn on_screen_ring(&self, angle: f32, radius: f32) -> Vec3 {
        self.on_circle(self.screen_axis(), Vec3::Y, angle, radius)
    }
}

/// How far it has turned, in degrees, and around what.
fn turned(before: Quat, now: Quat) -> (Vec3, f32) {
    let (axis, angle) = (now * before.inverse()).normalize().to_axis_angle();
    let degrees = angle.to_degrees();
    if degrees > 180.0 {
        (-axis, 360.0 - degrees)
    } else {
        (axis, degrees)
    }
}

/// `turnedAbout` — around that axis, either way, by about what was dragged. The angle alone would be right for a
/// gizmo that took the wrong ring.
fn is_turned_about(before: Quat, now: Quat, around: Vec3) -> bool {
    let (axis, degrees) = turned(before, now);
    axis.dot(around.normalize()).abs() > 0.95 && (degrees - 40.0).abs() < 20.0
}

/// `GizmoRotateScenario`.
#[test]
fn gizmo_rotate() {
    scenario("gizmo_rotate", |t| {
        let bench = Bench::open(t, Mode::Rotate)?;
        let x = Handle::Axis(0);

        // A ring, by its near half, and by a little more than is drawn of it.
        bench.hover(t, bench.on_ring(Vec3::X, 0.0, RING), Some(x))?;
        bench.hover(t, bench.on_ring(Vec3::X, 0.0, RING + 0.05), Some(x))?;
        bench.point_at(t, bench.on_ring(Vec3::X, PI, RING))?;
        let behind = bench.gizmo().handle();
        t.check(
            "its far half is behind the ball",
            behind.is_some() && behind != Some(x),
        );
        let before = bench.rotation();
        let to = bench.on_ring(Vec3::X, DRAG_ANGLE, RING);
        bench.drag(t, bench.on_ring(Vec3::X, 0.0, RING), to, x)?;
        t.check(
            "it turned about X",
            is_turned_about(before, bench.rotation(), Vec3::X),
        );

        // The one around all of it.
        let before = bench.rotation();
        let (from, to) = (
            bench.on_screen_ring(0.0, SCREEN_RING),
            bench.on_screen_ring(DRAG_ANGLE, SCREEN_RING),
        );
        bench.drag(t, from, to, Handle::Screen)?;
        let around = bench.screen_axis();
        t.check(
            "it turned as the screen does",
            is_turned_about(before, bench.rotation(), around),
        );

        // The ball, there and back again.
        bench.hover(t, bench.center(), Some(Handle::Trackball))?;
        let (grab, rolled) = (
            bench.on_screen_ring(0.0, 0.4),
            bench.on_screen_ring(FRAC_PI_2, 0.55),
        );
        let before = bench.rotation();
        let degrees = || turned(before, bench.rotation()).1;
        bench.hover(t, grab, Some(Handle::Trackball))?;
        bench.press(t, 0)?;
        t.check(
            "a press does not turn it",
            bench.gizmo().is_dragging() && degrees() < 0.5,
        );
        bench.point_at(t, rolled)?;
        t.check("rolling does", degrees() > 15.0);
        bench.point_at(t, grab)?;
        t.check("and back it is as it was", degrees() < 5.0);
        bench.release(t, 0)?;

        // Called off with the other button.
        let before = bench.rotation();
        let degrees = || turned(before, bench.rotation()).1;
        bench.point_at(t, grab)?;
        bench.press(t, 0)?;
        bench.point_at(t, rolled)?;
        t.check("it turned", degrees() > 15.0);
        bench.press(t, 1)?;
        t.check(
            "it is called off",
            !bench.gizmo().is_dragging() && degrees() < 0.5,
        );
        t.check("and the camera stays", !bench.editor().is_flying());
        bench.release(t, 1)?;
        bench.release(t, 0)?;
        t.check("whatever is let go then", degrees() < 0.5);
        bench.hover(t, bench.on_screen_ring(0.0, 2.2), None)
    });
}

fn is_near(a: Vec3, b: Vec3, tolerance: f32) -> bool {
    (a - b).abs().max_element() < tolerance
}

/// `GizmoScaleScenario` — in perspective and without.
#[test]
fn gizmo_scale() {
    scenario("gizmo_scale", |t| {
        let bench = Bench::open(t, Mode::Scale)?;
        bench.set_scale(START_SCALE);
        let axis = |axis: Vec3, by: f32| bench.away(axis * by);
        let grown = 1.0 + DRAG_DISTANCE;

        let to = axis(Vec3::X, AXIS_LENGTH + DRAG_DISTANCE);
        bench.drag(t, axis(Vec3::X, AXIS_LENGTH), to, Handle::Axis(0))?;
        let expected = START_SCALE + Vec3::X * DRAG_DISTANCE;
        t.check(
            "only X grew, by what was dragged",
            is_near(bench.scale(), expected, 0.15),
        );
        bench.set_scale(START_SCALE);

        let across = Vec3::new(0.0, 1.0, 1.0);
        let from = bench.away(across * PLANE_CENTER);
        let to = from + across.normalize() * DRAG_DISTANCE * bench.unit();
        bench.drag(t, from, to, Handle::Plane(0))?;
        let expected = Vec3::new(1.0, grown, grown);
        t.check(
            "the other two grew alike",
            is_near(bench.scale() / START_SCALE, expected, 0.15),
        );
        bench.set_scale(START_SCALE);

        // All of it from the middle, there, back, and through.
        let factor = || bench.scale() / START_SCALE;
        let middle = |by: f32| bench.away(bench.diagonal() * by);
        bench.hover(t, bench.center(), Some(Handle::Uniform))?;
        bench.press(t, 0)?;
        bench.point_at(t, middle(DRAG_DISTANCE))?;
        t.check(
            "all three by one factor",
            is_near(factor(), Vec3::splat(grown), 0.15),
        );
        bench.point_at(t, bench.center())?;
        t.check("back it is as it was", is_near(factor(), Vec3::ONE, 0.15));
        bench.point_at(t, middle(-2.0))?;
        t.check(
            "it is not turned inside out",
            bench.scale().min_element() > 0.0,
        );
        bench.release(t, 0)?;
        bench.set_scale(START_SCALE);

        // Without perspective it is as large, and is grabbed where it is seen.
        let size = || {
            bench
                .project(bench.center())
                .distance(bench.project(middle(1.0)))
        };
        let before = size();
        bench.look(bench.center(), true);
        t.frames(3)?;
        t.check("it is as large", (size() - before).abs() < before * 0.1);
        bench.drag(t, bench.center(), middle(DRAG_DISTANCE), Handle::Uniform)?;
        t.check(
            "it grows as much",
            is_near(factor(), Vec3::splat(grown), 0.15),
        );
        bench.hover(t, axis(Vec3::X, AXIS_LENGTH), Some(Handle::Axis(0)))?;
        bench.set_scale(Vec3::splat(0.5));
        // Far beside what is looked at, over nothing.
        let camera = bench.editor().gizmo_view().camera;
        let right = (camera.center - camera.eye()).cross(Vec3::Y).normalize();
        bench.look(bench.center() + right * 3.5, true);
        t.frames(3)?;
        bench.hover(t, axis(Vec3::Y, AXIS_LENGTH), Some(Handle::Axis(1)))?;
        bench.look(bench.center(), false);
        t.frames(3)?;
        bench.hover(t, middle(2.5), None)
    });
}

/// `GizmoTranslateScenario`.
#[test]
fn gizmo_translate() {
    scenario("gizmo_translate", |t| {
        let bench = Bench::open(t, Mode::Translate)?;
        let (start, unit) = (bench.center(), bench.unit());
        let moved = |by: Vec3| (bench.center() - start).distance(by * unit) < 0.1 * unit;
        let back = || bench.target.transform().borrow_mut().set_position(start);
        let from = bench.away(Vec3::X * AXIS_LENGTH);
        let (to, way) = (
            bench.away(Vec3::X * (AXIS_LENGTH + DRAG_DISTANCE)),
            Vec3::X * DRAG_DISTANCE,
        );
        bench.drag(t, from, to, Handle::Axis(0))?;
        t.check("along X, by what was dragged", moved(way));
        back();

        bench.point_at(t, from)?;
        bench.press(t, 0)?;
        bench.point_at(t, to)?;
        t.check("it moved", moved(way));
        bench.press(t, 1)?;
        t.check(
            "and is called off",
            !bench.gizmo().is_dragging() && moved(Vec3::ZERO),
        );
        t.check("and the camera stays", !bench.editor().is_flying());
        bench.release(t, 1)?;
        bench.release(t, 0)?;
        t.check("whatever is let go then", moved(Vec3::ZERO));

        // Not the same both ways, so that it is no slide along the diagonal.
        let (from, way) = (
            bench.away(Vec3::new(0.0, 1.0, 1.0) * PLANE_CENTER),
            Vec3::new(0.0, 0.4, 0.25),
        );
        bench.drag(t, from, from + way * unit, Handle::Plane(0))?;
        t.check("in its plane, and not along X", moved(way));
        back();

        bench.hover(t, start, Some(Handle::Free))?;
        bench.press(t, 0)?;
        let way = bench.diagonal() * DRAG_DISTANCE;
        bench.point_at(t, start + way * unit)?;
        t.check("where the pointer went", moved(way));
        bench.point_at(t, start)?;
        t.check("and back", moved(Vec3::ZERO));
        bench.release(t, 0)?;
        bench.hover(t, bench.away(Vec3::Y * 2.5), None)
    });
}

/// `SceneCompileCancelScenario`. There is no other thread that could go on with buffers that are gone, and that
/// is what it is about. What is left: one that is dropped part-way asks for nothing more, the one in its place
/// begins anew, and one that is left alone gets through every block of every layer.
#[test]
fn scene_compile_cancel() {
    const SIDE: i32 = 7;
    let blocks = || (0..SIDE * SIDE).map(|at| BlockPos::new(at % SIDE, 0, at / SIDE));
    let mut asked = Vec::new();
    let mut compile = SceneCompile::new(blocks());
    assert!(!compile.advance(60, || false, |step| asked.push(step)));
    assert!(compile.progress() > 0.0 && compile.progress() < 1.0);
    drop(compile);
    assert_eq!(asked.len(), 60);

    let mut compile = SceneCompile::new(blocks());
    assert_eq!(compile.progress(), 0.0);
    let (mut asked, mut frames) = (Vec::new(), 1);
    while !compile.advance(20, || false, |step| asked.push(step)) {
        frames += 1;
    }
    assert_eq!(
        (compile.progress(), frames),
        (1.0, asked.len().div_ceil(20))
    );
    for layer in RenderLayer::ALL {
        let own = asked
            .iter()
            .filter(|step| matches!(step, CompileStep::Block(own, _) if *own == layer));
        assert_eq!(own.count(), blocks().count());
        assert!(asked.contains(&CompileStep::LayerDone(layer)));
    }
}
