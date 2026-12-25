//! `SceneWalkTest` — every object of a scene once, from its root.
//!
//! Java's test has a scene that keeps a list of who was put under another, and an object tells it. That is for a
//! scene that keeps its roots at hand. [`SceneObjects`] works them out whenever it is asked, so there is nobody to
//! tell, and `reparentingTellsTheScene` is what is left when both were done: the roots.
//!
//! Dropped is `beforeAndAfterWrapEveryObject`, about two callbacks around an object and all that is under it. They
//! were there to change the state of a device, and went with it. It would catch a state that is put back before the
//! children were drawn.
//!
//! Not repeated from `editor::ui::scene::objects`: that a tree is walked once from its root, and that an object put
//! under another is no root any more.

use std::rc::Rc;

use ldlib2::editor::ui::scene::objects::{SceneObject, SceneObjects};
use ldlib2::math::Transform;
use ldlib2::math::transform::TransformRef;
use uuid::Uuid;

struct Object(TransformRef);

impl SceneObject for Object {
    fn transform(&self) -> &TransformRef {
        &self.0
    }
}

impl Object {
    fn new() -> Rc<Self> {
        Rc::new(Self(Transform::new()))
    }

    fn id(&self) -> Uuid {
        self.0.borrow().id
    }
}

fn scene(objects: &[&Rc<Object>]) -> SceneObjects {
    let mut scene = SceneObjects::default();
    let objects = objects.iter();
    scene.add(objects.map(|own| Rc::clone(own) as Rc<dyn SceneObject>));
    scene
}

fn ids(objects: Vec<Rc<dyn SceneObject>>) -> Vec<Uuid> {
    let objects = objects.iter();
    objects.map(|own| own.transform().borrow().id).collect()
}

/// `reparentingTellsTheScene`.
#[test]
fn an_object_taken_out_from_under_another_is_a_root_again() {
    let (first, second) = (Object::new(), Object::new());
    let scene = scene(&[&first, &second]);
    Transform::set_parent(&second.0, Some(&first.0), false);
    assert_eq!(ids(scene.roots()), [first.id()]);
    Transform::set_parent(&second.0, None, false);
    assert_eq!(ids(scene.roots()), [first.id(), second.id()]);
    assert_eq!(ids(scene.walk()), [first.id(), second.id()]);
}

/// `aChildInAnotherSceneIsARootThere`.
#[test]
fn an_object_is_a_root_where_its_parent_is_not() {
    let (root, child) = (Object::new(), Object::new());
    Transform::set_parent(&child.0, Some(&root.0), false);
    let (here, there) = (scene(&[&root]), scene(&[&child]));
    assert_eq!(ids(there.roots()), [child.id()]);
    assert_eq!(ids(there.walk()), [child.id()]);
    assert_eq!(ids(here.walk()), [root.id()], "and here it is not walked");
}
