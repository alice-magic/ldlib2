//! `sceneeditor.sceneobject` — things in a scene that are not blocks, and which of them a click is for.
//!
//! In Java there are three interfaces, `ISceneObject`, `ISceneInteractable` and `ISceneRendering`, and
//! whoever walks a scene asks each object which of them it is. Here they are one trait, [`SceneObject`],
//! whose methods do nothing by default. `SceneObject` the class is a transform and a list of children kept
//! at hand, and that is a [`Transform`] in a field.
//!
//! `IScene` is [`SceneObjects`]. What is under what is only in the transforms. In Java adding one adds what is
//! under it, for a transform there knows its object. Here one does not, so [`SceneObjects::add`] takes all of
//! them. Removing one takes what is under it along.
//!
//! `TransformRef` is gone. It is the id of a transform in a file, and `Option<Uuid>` is that:
//! [`SceneObjects::get`] finds the object.
//!
//! # Deviations
//!
//! - `preDraw` and `postDraw` are gone. They are there to change the state of the device around the vertices,
//!   and an item says itself [whether it is on top](SceneItem::Faces::is_on_top).

use std::rc::Rc;

use glam::{Mat4, Vec3};
use uuid::Uuid;

use super::shapes::SceneItem;
use crate::math::Ray;
use crate::math::transform::{Transform, TransformRef};
use crate::utils::data::BlockState;
use crate::utils::ray::clip;
use crate::utils::shape::Aabb;

/// `ISceneObject`, `ISceneInteractable` and `ISceneRendering`.
pub trait SceneObject {
    /// `transform`. Its id is the object's.
    fn transform(&self) -> &TransformRef;

    /// `getCollisionShape` — the boxes it is hit by, in its own space. Without any it is asked about a click
    /// that nothing else wants.
    fn shape(&self) -> Vec<Aabb> {
        Vec::new()
    }

    /// `onMouseClick`. True when that is what the click was for, and then nobody behind it hears of it.
    fn on_click(&self, _ray: &Ray) -> bool {
        false
    }

    /// `onMouseDrag` — the pointer moved after a click that something wanted.
    fn on_drag(&self, _ray: &Ray) {}

    /// `onMouseRelease` — the button was let go after that.
    fn on_release(&self, _ray: &Ray) {}

    /// `updateTick`.
    fn on_tick(&self) {}

    /// `updateFrame`, with how many ticks went by since the last.
    fn on_frame(&self, _ticks: f32) {}

    /// `drawInternal` — what it looks like, in its own space.
    fn draw(&self) -> Vec<SceneItem> {
        Vec::new()
    }

    /// `onDestroy` — it was taken out of the scene.
    fn on_removed(&self) {}
}

type Object = Rc<dyn SceneObject>;

fn id_of(object: &Object) -> Uuid {
    object.transform().borrow().id
}

/// `ISceneInteractable.clip` — how far along `ray`, from 0 to 1, it hits an object. `None` when it does not.
fn hit(object: &Object, ray: &Ray) -> Option<f64> {
    let to_local = object.transform().borrow().world_to_local_matrix();
    // One that is scaled to nothing cannot be hit.
    let ray = to_local.is_finite().then(|| ray.world_to_local(to_local))?;
    let (start, end) = (ray.start_pos.as_dvec3(), ray.end_pos.as_dvec3());
    let (_, point) = clip(&object.shape(), start, end)?;
    Some((point - start).length() / (end - start).length())
}

/// `IScene` — the objects of a scene, in the order they came.
#[derive(Clone, Default)]
pub struct SceneObjects(Vec<Object>);

impl SceneObjects {
    /// `addSceneObject` — several at once, so that each finds the one it is under, whatever comes first. One
    /// whose id is there already is left out.
    pub fn add(&mut self, objects: impl IntoIterator<Item = Object>) {
        let before = self.0.len();
        for object in objects {
            if self.get(id_of(&object)).is_none() {
                self.0.push(object);
            }
        }
        // Not asked of the objects then, for the one that wakes is borrowed.
        let known: Vec<_> = self
            .0
            .iter()
            .map(|o| (id_of(o), Rc::clone(o.transform())))
            .collect();
        let find = |id| {
            let found = known.iter().find(|(other, _)| *other == id);
            found.map(|(_, transform)| Rc::clone(transform))
        };
        for object in &self.0[before..] {
            Transform::awake(object.transform(), &find);
        }
    }

    /// `removeSceneObject` — takes one out, with what is under it. False when it is not there.
    pub fn remove(&mut self, id: Uuid) -> bool {
        let gone = self.take(id);
        Self::end(&gone);
        !gone.is_empty()
    }

    /// The first half of that: they are out, and were not told yet.
    pub(super) fn take(&mut self, id: Uuid) -> Vec<Object> {
        let mut gone = Vec::new();
        if let Some(object) = self.get(id) {
            self.collect(&object, &mut gone);
        }
        let is_gone = |other: &Object| gone.iter().any(|gone| Rc::ptr_eq(gone, other));
        self.0.retain(|other| !is_gone(other));
        gone
    }

    /// The second: `onDestroy` of each.
    pub(super) fn end(gone: &[Object]) {
        for object in gone {
            object.on_removed();
            object.transform().borrow_mut().destroy();
        }
    }

    /// `getSceneObject`.
    pub fn get(&self, id: Uuid) -> Option<Object> {
        self.0.iter().find(|object| id_of(object) == id).cloned()
    }

    /// `getAllSceneObjects`, in the order they came.
    pub fn all(&self) -> &[Object] {
        &self.0
    }

    /// `getRootSceneObjects` — those that are under none of the others.
    pub fn roots(&self) -> Vec<Object> {
        let is_root = |object: &&Object| {
            let parent = object.transform().borrow().parent();
            parent.is_none_or(|parent| self.get(parent.borrow().id).is_none())
        };
        self.0.iter().filter(is_root).cloned().collect()
    }

    /// `executeAll` from each of those — every object once, before what is under it.
    pub fn walk(&self) -> Vec<Object> {
        let mut found = Vec::new();
        for root in self.roots() {
            self.collect(&root, &mut found);
        }
        found
    }

    fn collect(&self, object: &Object, found: &mut Vec<Object>) {
        found.push(Rc::clone(object));
        let children = object.transform().borrow().children().to_vec();
        for child in children {
            if let Some(child) = self.get(child.borrow().id) {
                self.collect(&child, found);
            }
        }
    }

    // ---- picking ----

    /// `ScenePicking.order` — who is asked about a click: those it hits, the nearest first, and then those
    /// that have no shape.
    pub fn order(&self, ray: &Ray) -> Vec<Object> {
        let (mut hits, mut shapeless) = (Vec::new(), Vec::new());
        for object in self.walk() {
            if object.shape().is_empty() {
                shapeless.push(object);
            } else if let Some(at) = hit(&object, ray) {
                hits.push((at, object));
            }
        }
        hits.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        let hits = hits.into_iter().map(|(_, object)| object);
        hits.chain(shapeless).collect()
    }

    /// `ScenePicking.click` — asks them until one wants it. False when none does.
    pub fn click(&self, ray: &Ray) -> bool {
        self.order(ray).iter().any(|object| object.on_click(ray))
    }

    /// `renderAfterWorld` — what all of them look like, in the world.
    pub fn draw(&self) -> Vec<SceneItem> {
        let objects = self.walk().into_iter();
        objects
            .flat_map(|object| {
                let to_world = object.transform().borrow().local_to_world_matrix();
                let items = object.draw().into_iter();
                items.map(move |item| item.moved(to_world))
            })
            .collect()
    }
}

/// `BlockModelObject` — a block with its middle where the transform is.
pub struct BlockObject {
    transform: TransformRef,
    /// `blockState`.
    pub state: BlockState,
}

impl BlockObject {
    /// One of that block, at the origin.
    pub fn new(state: BlockState) -> Self {
        Self {
            transform: Transform::new(),
            state,
        }
    }
}

impl SceneObject for BlockObject {
    fn transform(&self) -> &TransformRef {
        &self.transform
    }

    fn draw(&self) -> Vec<SceneItem> {
        vec![SceneItem::Block {
            state: self.state.clone(),
            at: Mat4::from_translation(Vec3::splat(-0.5)),
        }]
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::RefCell;

    use glam::DVec3;

    use super::*;
    use crate::math::ITransform;

    type Log = Rc<RefCell<Vec<String>>>;

    /// A box of one block around its transform, that writes down what it hears.
    pub struct Named {
        name: &'static str,
        transform: TransformRef,
        takes: bool,
        has_shape: bool,
        log: Log,
    }

    impl Named {
        pub fn new(name: &'static str, x: f32, takes: bool, log: &Log) -> Rc<Self> {
            let transform = Transform::new();
            transform.borrow_mut().set_position(Vec3::X * x);
            Rc::new(Self {
                name,
                transform,
                takes,
                has_shape: true,
                log: Rc::clone(log),
            })
        }

        pub fn transform_id(&self) -> Uuid {
            self.transform.borrow().id
        }

        fn say(&self, what: &str) {
            self.log.borrow_mut().push(format!("{what}{}", self.name));
        }
    }

    impl SceneObject for Named {
        fn transform(&self) -> &TransformRef {
            &self.transform
        }

        fn shape(&self) -> Vec<Aabb> {
            let half = DVec3::splat(0.5);
            let shape = self.has_shape.then(|| Aabb::new(-half, half));
            shape.into_iter().collect()
        }

        fn on_click(&self, _: &Ray) -> bool {
            self.say("");
            self.takes
        }

        fn on_drag(&self, _: &Ray) {
            self.say("drag ");
        }

        fn on_release(&self, _: &Ray) {
            self.say("release ");
        }

        fn on_removed(&self) {
            self.say("removed ");
        }
    }

    fn walked(objects: &SceneObjects, log: &Log) -> Vec<String> {
        for object in objects.walk() {
            object.on_click(&along());
        }
        log.take()
    }

    fn along() -> Ray {
        Ray::new(Vec3::NEG_X * 10.0, Vec3::X * 100.0)
    }

    #[test]
    fn every_object_is_walked_once_from_its_root() {
        let (log, mut objects) = (Log::default(), SceneObjects::default());
        assert!(objects.walk().is_empty() && !objects.click(&along()) && objects.draw().is_empty());
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| Named::new(name, 0.0, false, &log));
        Transform::set_parent(&b.transform, Some(&a.transform), false);
        Transform::set_parent(&c.transform, Some(&b.transform), false);
        // Whatever comes first.
        objects.add([
            c.clone() as Object,
            d.clone(),
            b.clone(),
            a.clone(),
            a.clone(),
        ]);
        assert_eq!((objects.all().len(), objects.roots().len()), (4, 2));
        assert_eq!(walked(&objects, &log), ["d", "a", "b", "c"]);
        // One that is put under another is no root any more.
        Transform::set_parent(&d.transform, Some(&b.transform), false);
        assert_eq!(walked(&objects, &log), ["a", "b", "c", "d"]);

        let id = b.transform.borrow().id;
        assert!(objects.remove(id) && !objects.remove(id));
        assert_eq!(log.take(), ["removed b", "removed c", "removed d"]);
        assert_eq!(walked(&objects, &log), ["a"]);
        assert!(a.transform.borrow().children().is_empty());
    }

    #[test]
    fn an_object_from_a_file_finds_the_one_it_is_under() {
        let (log, mut objects) = (Log::default(), SceneObjects::default());
        let [parent, child] = ["parent", "child"].map(|name| Named::new(name, 0.0, false, &log));
        let id = parent.transform.borrow().id;
        child.transform.borrow_mut().set_parent_id(Some(id));
        objects.add([child.clone() as Object, parent.clone()]);
        assert_eq!(walked(&objects, &log), ["parent", "child"]);
        assert!(objects.get(id).is_some() && objects.get(Uuid::nil()).is_none());
    }

    #[test]
    fn a_click_is_for_the_nearest_that_wants_it() {
        let (log, mut objects) = (Log::default(), SceneObjects::default());
        let mut shapeless = Named::new("shapeless", 0.0, false, &log);
        Rc::get_mut(&mut shapeless).unwrap().has_shape = false;
        objects.add([
            shapeless as Object,
            Named::new("far", 9.0, false, &log),
            Named::new("near", 1.0, false, &log),
        ]);
        let aside = Named::new("aside", 5.0, true, &log);
        aside
            .transform
            .borrow_mut()
            .set_position(Vec3::new(5.0, 3.0, 0.0));
        objects.add([aside.clone() as Object]);
        assert!(!objects.click(&along()));
        assert_eq!(log.take(), ["near", "far", "shapeless"]);
        objects.add([Named::new("middle", 4.0, true, &log) as Object]);
        assert!(objects.click(&along()));
        assert_eq!(log.take(), ["near", "middle"]);
        // It is hit where its transform has it.
        aside
            .transform
            .borrow_mut()
            .set_local_scale(Vec3::splat(8.0));
        aside
            .transform
            .borrow_mut()
            .set_position(Vec3::new(5.0, 3.0, 0.0));
        assert!(objects.click(&along()));
        assert_eq!(log.take(), ["near", "aside"]);
        aside.transform.borrow_mut().set_local_scale(Vec3::ZERO);
        assert_eq!(objects.order(&along()).len(), 4);
    }

    #[test]
    fn a_block_is_drawn_around_its_transform() {
        let stone = BlockState::of("minecraft:stone");
        let block = Rc::new(BlockObject::new(stone.clone()));
        block.transform().borrow_mut().set_position(Vec3::Y * 3.0);
        let mut objects = SceneObjects::default();
        objects.add([block as Object]);
        let at = Mat4::from_translation(Vec3::new(-0.5, 2.5, -0.5));
        assert_eq!(objects.draw(), [SceneItem::Block { state: stone, at }]);
    }
}
