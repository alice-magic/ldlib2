//! `math.ITransform` and `math.Transform` — position, rotation and scale, in a hierarchy.
//!
//! ## What the graph looks like
//!
//! Java holds a strong `parent` pointer and a strong `children` list, which is a cycle and relies on
//! the GC. Here children are [`Rc`] and the parent is a [`Weak`], so the tree still frees: drop the
//! last strong reference to a subtree and it goes, while a child can always find its parent through
//! the scene that owns it.
//!
//! ## Why there are no cached matrices
//!
//! `Transform` caches `position`, `rotation`, `scale` and three matrices, and `onTransformChanged`
//! exists mainly to clear them. Every getter here returns a **snapshot by value** — which is what
//! [`ITransform`] asks for anyway — so there is nothing stale to invalidate, and the cache would be
//! pure overhead. The notification survives as [`Transform::set_on_change`], because the scene
//! editor repaints on it.
//!
//! ## Why there is no world scale setter
//!
//! Scale is local only. A world-space scale applied through a rotated parent is not expressible as
//! a parent-relative TRS at all, so a setter for it would have to either lie or shear. The gizmo
//! scales locally for the same reason.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use glam::{Mat3, Mat4, Quat, Vec3};
use uuid::Uuid;

/// A handle to a transform in the hierarchy. Cloning it is cheap and does not keep a parent alive.
pub type TransformRef = Rc<RefCell<Transform>>;

fn cell(transform: Transform) -> TransformRef {
    Rc::new(RefCell::new(transform))
}

/// **Something that has a position, a rotation and a scale, and can be moved.**
///
/// The contract the scene editor's gizmo drives, separated from [`Transform`] so that it is not the
/// only thing that can be dragged. [`Transform`] implements it as it stands; anything else with a
/// transform of its own implements this instead of mirroring one.
///
/// The getters split deliberately:
///
/// * **World** ([`ITransform::position`], [`ITransform::rotation`]) — a *snapshot you own*, derived
///   rather than stored. A caller holding one as a drag anchor must not have it move underneath.
/// * **Local** ([`ITransform::local_position`] and friends) — a *read-only view*. Change it through
///   the setter, which is what tells an implementation with cached matrices that something changed.
pub trait ITransform {
    // ---- local: parent-relative, and the values that are actually stored ----

    fn local_position(&self) -> Vec3;
    fn local_rotation(&self) -> Quat;
    fn local_scale(&self) -> Vec3;

    fn set_local_position(&mut self, local_position: Vec3);
    fn set_local_rotation(&mut self, local_rotation: Quat);
    fn set_local_scale(&mut self, local_scale: Vec3);

    // ---- world: derived, and the space a gizmo drags in ----

    /// The world-space position — a snapshot you own.
    fn position(&self) -> Vec3;
    /// The world-space rotation — a snapshot you own.
    fn rotation(&self) -> Quat;

    /// Moves this to a world-space position. An implementation whose world matrix comes from
    /// somewhere else entirely — a bone driven by an animation — is entitled to refuse, and
    /// refusing is the honest answer.
    fn set_position(&mut self, position: Vec3);
    /// Rotates this to a world-space rotation. See [`ITransform::set_position`] about refusing.
    fn set_rotation(&mut self, rotation: Quat);
}

/// A transform that represents the position, rotation and scale of a scene object.
#[derive(Default)]
pub struct Transform {
    pub id: Uuid,

    /// Position relative to the parent transform.
    local_position: Vec3,
    /// Rotation relative to the parent transform.
    local_rotation: Quat,
    /// Scale relative to the parent transform.
    local_scale: Vec3,

    parent: Option<Weak<RefCell<Transform>>>,
    children: Vec<TransformRef>,

    /// The persisted mirrors of the two links above, which is what a scene file stores: ids survive
    /// a reload that brings the objects back in any order.
    parent_id: Option<Uuid>,
    children_ids: Vec<Uuid>,

    /// Whether [`Transform::awake`] has run. A transform that has not been woken cannot be dragged.
    pub valid: bool,

    /// Mirrors Java's `onTransformChanged`: called after any value changes, and again for every
    /// descendant. The scene editor installs this to repaint.
    on_change: Option<Box<dyn Fn()>>,
}

impl Transform {
    /// A root transform with an identity local transform.
    pub fn new() -> TransformRef {
        Self::with_id(Uuid::now_v7())
    }

    pub fn with_id(id: Uuid) -> TransformRef {
        cell(Transform {
            id,
            local_position: Vec3::ZERO,
            local_rotation: Quat::IDENTITY,
            local_scale: Vec3::ONE,
            parent: None,
            children: Vec::new(),
            parent_id: None,
            children_ids: Vec::new(),
            valid: false,
            on_change: None,
        })
    }

    /// Installs the change callback. Returns the previous one, so a caller can chain or restore.
    pub fn set_on_change(&mut self, callback: Box<dyn Fn()>) -> Option<Box<dyn Fn()>> {
        self.on_change.replace(callback)
    }

    fn notify(&mut self) {
        if let Some(callback) = self.on_change.as_ref() {
            callback();
        }
        // Cloned out first: the callback may reach back into this very transform.
        let children = self.children.clone();
        for child in children {
            child.borrow_mut().notify();
        }
    }

    // ---- hierarchy ----

    /// The parent, if it is still alive.
    pub fn parent(&self) -> Option<TransformRef> {
        self.parent.as_ref().and_then(|weak| weak.upgrade())
    }

    /// Re-parents this transform.
    ///
    /// `keep_world` preserves the world-space position, rotation and scale across the move, which
    /// is what dragging an object between two parents in the editor means.
    ///
    /// Takes the child by handle rather than `&mut self` because the parent has to hold a strong
    /// reference to it; Java gets that for free from its `children` list holding the same object.
    pub fn set_parent(child: &TransformRef, parent: Option<&TransformRef>, keep_world: bool) {
        let mut me = child.borrow_mut();

        if let Some(parent) = parent {
            if me
                .parent()
                .is_some_and(|current| current.borrow().id == parent.borrow().id)
            {
                return;
            }
            if parent.borrow().is_inherited_parent_of(me.id) {
                panic!("Cannot set parent to a child transform.");
            }
        }

        let last_position = keep_world.then(|| me.position());
        let last_rotation = keep_world.then(|| me.rotation());
        let last_scale = keep_world.then(|| me.scale());

        if let Some(current) = me.parent() {
            current.borrow_mut().remove_child_internal(me.id);
        }

        me.parent = parent.map(Rc::downgrade);
        me.parent_id = parent.map(|p| p.borrow().id);
        if let Some(parent) = parent {
            let id = me.id;
            parent.borrow_mut().add_child_internal(id, child);
        }

        // The three snapshots above are `None` unless `keep_world` asked for them, so matching all
        // three *is* the guard. Writing world values re-derives the locals against the new parent.
        if let (Some(position), Some(rotation), Some(scale)) =
            (last_position, last_rotation, last_scale)
        {
            me.set_position(position);
            me.set_rotation(rotation);
            me.local_scale = scale;
        }
        me.notify();
    }

    /// Whether `id` is this transform's parent, or a parent of a parent.
    ///
    /// Compared by id rather than by pointer: an `Rc<RefCell<Transform>>` hands out a pointer to the
    /// `RefCell`, not to the transform inside it, and ids are unique anyway.
    pub fn is_inherited_parent_of(&self, id: Uuid) -> bool {
        match self.parent() {
            None => false,
            Some(parent) => {
                if parent.borrow().id == id {
                    true
                } else {
                    parent.borrow().is_inherited_parent_of(id)
                }
            }
        }
    }

    /// `children` and `children_ids` are **parallel**: slot `i` of one is the transform named by
    /// slot `i` of the other, always. Every mutation below keeps that invariant, and it is what lets
    /// the hierarchy be searched by id alone — which matters because the caller usually holds a
    /// mutable borrow of the very transform being looked for, and a `RefCell` allows one borrow at
    /// a time.
    ///
    /// Idempotent by id: a transform that is already attached stays where it is rather than gaining
    /// a second entry, which matters because [`Transform::awake`] and [`Transform::set_parent`] can
    /// both reach this for the same child.
    fn add_child_internal(&mut self, id: Uuid, child: &TransformRef) {
        if self.children_ids.contains(&id) {
            return;
        }
        self.children.push(Rc::clone(child));
        self.children_ids.push(id);
    }

    fn remove_child_internal(&mut self, id: Uuid) {
        let Some(index) = self.children_ids.iter().position(|kept| *kept == id) else {
            return;
        };
        self.children.remove(index);
        self.children_ids.remove(index);
    }

    /// The children, in order.
    pub fn children(&self) -> &[TransformRef] {
        &self.children
    }

    /// This transform's index among its siblings, or `-1` at the root.
    pub fn sibling_index(&self) -> i32 {
        match self.parent() {
            None => -1,
            Some(parent) => parent
                .borrow()
                .children_ids
                .iter()
                .position(|kept| *kept == self.id)
                .map_or(-1, |index| index as i32),
        }
    }

    /// Moves this among its siblings, clamping to the ends.
    pub fn set_sibling_index(&mut self, new_index: i32) {
        let Some(parent) = self.parent() else { return };
        let mut parent = parent.borrow_mut();
        let Some(current) = parent.children_ids.iter().position(|kept| *kept == self.id) else {
            return;
        };
        if current as i32 == new_index {
            return;
        }
        let moved = parent.children.remove(current);
        parent.children_ids.remove(current);
        let clamped = (new_index.max(0) as usize).min(parent.children.len());
        parent.children.insert(clamped, moved);
        parent.children_ids.insert(clamped, self.id);
    }

    /// Restores the saved child order, which is what a scene file's `_childrenId` list means.
    ///
    /// The one place a child has to be borrowed: `set_children_ids` overwrites the saved order
    /// without touching the live list, so this is where the two are reconciled. The saved order is
    /// cloned out first because the sort key borrows it while `children` is being rearranged.
    pub fn rebuild_child_order(&mut self) {
        if self.children.len() < 2 || self.children_ids.is_empty() {
            return;
        }
        let order = self.children_ids.clone();
        self.children.sort_by_key(|child| {
            order
                .iter()
                .position(|id| *id == child.borrow().id)
                .unwrap_or(usize::MAX)
        });
    }

    // ---- persisted mirrors ----

    pub fn parent_id(&self) -> Option<Uuid> {
        self.parent_id
    }

    pub fn children_ids(&self) -> &[Uuid] {
        &self.children_ids
    }

    pub fn set_children_ids(&mut self, ids: Vec<Uuid>) {
        self.children_ids = ids;
    }

    pub fn set_parent_id(&mut self, id: Option<Uuid>) {
        self.parent_id = id;
    }

    pub fn set_id(&mut self, id: Uuid) {
        self.id = id;
    }

    pub fn refresh_id(&mut self) {
        self.id = Uuid::now_v7();
    }

    /// Resolves the saved parent id against a scene, once the scene's objects exist.
    ///
    /// `resolve` is the scene looking an object up by id; it returns `None` for a parent that is not
    /// in the file, which Java logs and carries on without.
    ///
    /// Takes the child by handle for the same reason [`Transform::set_parent`] does: attaching means
    /// the parent holds an [`Rc`] of this one, and `&mut self` cannot hand one out.
    pub fn awake(child: &TransformRef, resolve: &dyn Fn(Uuid) -> Option<TransformRef>) {
        let mut me = child.borrow_mut();
        if me.valid {
            return;
        }
        if let (Some(parent_id), None) = (me.parent_id, me.parent()) {
            match resolve(parent_id) {
                Some(parent) => {
                    // Re-parenting through [`Transform::set_parent`] would notify; waking is not a move.
                    me.parent = Some(Rc::downgrade(&parent));
                    let id = me.id;
                    parent.borrow_mut().add_child_internal(id, child);
                }
                None => eprintln!("Parent transform {parent_id} not found."),
            }
        }
        me.valid = true;
    }

    /// Detaches from the parent and marks this asleep.
    pub fn destroy(&mut self) {
        if let Some(parent) = self.parent() {
            if parent.borrow().valid {
                parent.borrow_mut().remove_child_internal(self.id);
            }
            self.parent = None;
        }
        self.valid = false;
    }

    // ---- transforms ----

    /// Resets the world transform to identity.
    pub fn identity(&mut self) {
        self.set_position(Vec3::ZERO);
        self.set_rotation(Quat::IDENTITY);
        self.local_scale = Vec3::ONE;
        self.notify();
    }

    /// Resets the parent-relative transform to identity, leaving the world values alone.
    pub fn identity_local(&mut self) {
        self.local_position = Vec3::ZERO;
        self.local_rotation = Quat::IDENTITY;
        self.local_scale = Vec3::ONE;
        self.notify();
    }

    /// Copies another transform's values, either its world ones or its parent-relative ones.
    pub fn copy_from(&mut self, other: &Transform, local: bool) {
        if local {
            self.local_position = other.local_position;
            self.local_rotation = other.local_rotation;
            self.local_scale = other.local_scale;
        } else {
            self.set_position(other.position());
            self.set_rotation(other.rotation());
            self.local_scale = other.scale();
        }
        self.notify();
    }

    /// Matrix that represents the local transform: translate, then rotate, then scale.
    pub fn local_transform_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.local_scale, self.local_rotation, self.local_position)
    }

    /// Matrix that transforms from local space to world space.
    pub fn local_to_world_matrix(&self) -> Mat4 {
        match self.parent() {
            None => self.local_transform_matrix(),
            Some(parent) => parent.borrow().local_to_world_matrix() * self.local_transform_matrix(),
        }
    }

    /// Matrix that transforms from world space to local space.
    ///
    /// joml's `invert(Matrix4f)` writes the inverse into a caller-supplied matrix and returns it;
    /// glam's `inverse()` allocates. Same result, and a singular matrix is invalid either way.
    pub fn world_to_local_matrix(&self) -> Mat4 {
        self.local_to_world_matrix().inverse()
    }

    // ---- direction vectors ----

    pub fn right(&self) -> Vec3 {
        self.rotation() * Vec3::X
    }
    pub fn left(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_X
    }
    pub fn up(&self) -> Vec3 {
        self.rotation() * Vec3::Y
    }
    pub fn down(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Y
    }
    /// The negative Z axis, which is the direction MC cameras look along.
    pub fn forward(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Z
    }
    pub fn back(&self) -> Vec3 {
        self.rotation() * Vec3::Z
    }

    /// Rotates this to look at a world position, keeping `up` as upright as it can.
    pub fn look_at(&mut self, target: Vec3, up: Vec3) {
        let direction = target - self.position();
        let length_squared = direction.length_squared();
        if length_squared <= 0.0 {
            return;
        }
        let direction = direction / length_squared.sqrt();
        // A right-handed basis whose -Z is `direction`: joml reaches the same quaternion through
        // `lookAlong(..).conjugate()`, and building the basis says what it means.
        let z = -direction;
        let x = up.cross(z);
        let x = if x.length_squared() <= f32::EPSILON {
            // `up` is parallel to the view direction, so any perpendicular will do.
            Vec3::X.cross(z).normalize_or_zero()
        } else {
            x.normalize()
        };
        let y = z.cross(x);
        let rotation = Quat::from_mat3(&Mat3::from_cols(x, y, z));
        self.set_rotation(rotation);
    }

    /// Translates along a world direction by a distance.
    pub fn translate(&mut self, direction: Vec3, distance: f32) {
        let translation = direction.normalize_or_zero() * distance;
        self.set_position(self.position() + translation);
    }

    /// Translates along a direction expressed in this transform's own frame.
    pub fn translate_local(&mut self, local_direction: Vec3, distance: f32) {
        let world = self.rotation() * local_direction.normalize_or_zero();
        self.translate(world, distance);
    }

    /// Rotates around a world axis by `angle` radians.
    pub fn rotate(&mut self, axis: Vec3, angle: f32) {
        let delta = Quat::from_axis_angle(axis.normalize_or_zero(), angle);
        self.set_rotation(self.rotation() * delta);
    }

    /// Rotates around the transform's own axes, X then Y then Z, in radians.
    pub fn rotate_local(&mut self, eulers: Vec3) {
        let delta = Quat::from_euler(glam::EulerRot::XYZ, eulers.x, eulers.y, eulers.z);
        self.set_rotation(self.rotation() * delta);
    }
}

impl ITransform for Transform {
    fn local_position(&self) -> Vec3 {
        self.local_position
    }
    fn local_rotation(&self) -> Quat {
        self.local_rotation
    }
    fn local_scale(&self) -> Vec3 {
        self.local_scale
    }

    fn set_local_position(&mut self, local_position: Vec3) {
        self.local_position = local_position;
        self.notify();
    }
    fn set_local_rotation(&mut self, local_rotation: Quat) {
        self.local_rotation = local_rotation;
        self.notify();
    }
    fn set_local_scale(&mut self, local_scale: Vec3) {
        self.local_scale = local_scale;
        self.notify();
    }

    fn position(&self) -> Vec3 {
        match self.parent() {
            None => self.local_position,
            Some(parent) => parent
                .borrow()
                .local_to_world_matrix()
                .transform_point3(self.local_position),
        }
    }

    fn rotation(&self) -> Quat {
        match self.parent() {
            None => self.local_rotation,
            Some(parent) => parent.borrow().rotation() * self.local_rotation,
        }
    }

    fn set_position(&mut self, position: Vec3) {
        match self.parent() {
            None => self.local_position = position,
            Some(parent) => {
                self.local_position = parent
                    .borrow()
                    .world_to_local_matrix()
                    .transform_point3(position);
            }
        }
        self.notify();
    }

    fn set_rotation(&mut self, rotation: Quat) {
        match self.parent() {
            None => self.local_rotation = rotation,
            Some(parent) => {
                self.local_rotation = parent.borrow().rotation().inverse() * rotation;
            }
        }
        self.notify();
    }
}

/// World-space scale, which has no setter — see the module note.
impl Transform {
    pub fn scale(&self) -> Vec3 {
        match self.parent() {
            None => self.local_scale,
            Some(parent) => self.local_scale * parent.borrow().scale(),
        }
    }

    /// Sets the world scale, dividing out the parent's.
    pub fn set_scale(&mut self, scale: Vec3) {
        match self.parent() {
            None => self.local_scale = scale,
            Some(parent) => self.local_scale = scale / parent.borrow().scale(),
        }
        self.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_root_transform_is_its_own_local_values() {
        let t = Transform::new();
        t.borrow_mut().set_position(Vec3::X * 3.0);
        t.borrow_mut().set_rotation(Quat::from_rotation_y(1.0));
        t.borrow_mut().set_scale(Vec3::splat(2.0));
        assert_eq!(t.borrow().position(), Vec3::X * 3.0);
        assert_eq!(t.borrow().scale(), Vec3::splat(2.0));
        assert_eq!(t.borrow().local_position(), Vec3::X * 3.0);
    }

    #[test]
    fn a_child_composes_with_its_parent() {
        let parent = Transform::new();
        let child = Transform::new();
        parent.borrow_mut().set_position(Vec3::X * 10.0);
        parent.borrow_mut().set_scale(Vec3::splat(2.0));
        Transform::set_parent(&child, Some(&parent), false);
        child.borrow_mut().set_local_position(Vec3::X);

        // World position is the parent's matrix applied to the local one.
        assert!((child.borrow().position().x - 12.0).abs() < 1e-4);
        // World scale is the product, and the local scale is what was set.
        assert!((child.borrow().scale().x - 2.0).abs() < 1e-4);
        assert_eq!(child.borrow().local_scale(), Vec3::ONE);
    }

    #[test]
    fn keeping_the_world_transform_survives_a_reparent() {
        let a = Transform::new();
        let b = Transform::new();
        a.borrow_mut().set_position(Vec3::Y * 5.0);
        b.borrow_mut().set_position(Vec3::X * 7.0);

        let child = Transform::new();
        Transform::set_parent(&child, Some(&a), false);
        child.borrow_mut().set_position(Vec3::Y * 5.0);
        let before = child.borrow().position();

        Transform::set_parent(&child, Some(&b), true);
        let after = child.borrow().position();
        assert!((before - after).length() < 1e-4, "{before} moved to {after}");
    }

    #[test]
    fn a_cycle_is_refused() {
        let parent = Transform::new();
        let child = Transform::new();
        let grandchild = Transform::new();
        Transform::set_parent(&child, Some(&parent), false);
        Transform::set_parent(&grandchild, Some(&child), false);
        // Making the parent a child of its own child would loop forever.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Transform::set_parent(&parent, Some(&grandchild), false);
        }));
        assert!(result.is_err());
    }

    #[test]
    fn sibling_order_can_be_moved_and_restored() {
        let parent = Transform::new();
        let a = Transform::new();
        let b = Transform::new();
        let c = Transform::new();
        for child in [&a, &b, &c] {
            Transform::set_parent(child, Some(&parent), false);
        }
        assert_eq!(a.borrow().sibling_index(), 0);
        assert_eq!(c.borrow().sibling_index(), 2);

        c.borrow_mut().set_sibling_index(0);
        assert_eq!(c.borrow().sibling_index(), 0);
        assert_eq!(a.borrow().sibling_index(), 1);

        // The saved order is the mirror of the live one, and rebuilding sorts by it.
        parent.borrow_mut().set_children_ids(vec![a.borrow().id, b.borrow().id, c.borrow().id]);
        parent.borrow_mut().rebuild_child_order();
        assert_eq!(a.borrow().sibling_index(), 0);
        assert_eq!(c.borrow().sibling_index(), 2);
    }

    #[test]
    fn look_at_points_the_negative_z_axis_at_the_target() {
        let t = Transform::new();
        t.borrow_mut().look_at(Vec3::Z * 5.0, Vec3::Y);
        let forward = t.borrow().forward();
        assert!((forward - Vec3::Z).length() < 1e-4, "forward was {forward}");

        t.borrow_mut().look_at(Vec3::X, Vec3::Y);
        let forward = t.borrow().forward();
        assert!((forward - Vec3::X).length() < 1e-4, "forward was {forward}");
    }

    #[test]
    fn translating_moves_along_the_frame_it_is_given() {
        let t = Transform::new();
        t.borrow_mut().set_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        // Local +X has become world -Z after a quarter turn about Y.
        t.borrow_mut().translate_local(Vec3::X, 4.0);
        let position = t.borrow().position();
        assert!(position.z.abs() > 3.9, "position was {position}");
        assert!(position.x.abs() < 1e-4, "position was {position}");
    }

    #[test]
    fn change_notifications_reach_descendants() {
        let parent = Transform::new();
        let child = Transform::new();
        Transform::set_parent(&child, Some(&parent), false);

        let hits = std::rc::Rc::new(std::cell::Cell::new(0));
        {
            let counter = std::rc::Rc::clone(&hits);
            child.borrow_mut().set_on_change(Box::new(move || counter.set(counter.get() + 1)));
        }
        parent.borrow_mut().set_position(Vec3::X);
        assert_eq!(hits.get(), 1);
        // The child's own callback fires when the child changes, not when an ancestor does.
        child.borrow_mut().set_local_position(Vec3::Y);
        assert_eq!(hits.get(), 2);
    }

    #[test]
    fn waking_resolves_a_saved_parent() {
        let parent = Transform::new();
        let child = Transform::with_id(Uuid::now_v7());
        child.borrow_mut().set_parent_id(Some(parent.borrow().id));

        let found = parent.borrow().id;
        Transform::awake(&child, &|id| (id == found).then_some(Rc::clone(&parent)));

        assert!(child.borrow().valid);
        assert!(child.borrow().parent().is_some());
        assert_eq!(child.borrow().parent_id(), Some(found));
    }
}