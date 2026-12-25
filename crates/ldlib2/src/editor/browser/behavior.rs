//! `ResourceBehaviorCache` — what the kinds of resources can do in the folder that is open.
//!
//! # What is cached
//!
//! In Java, a whole `ResourceProviderContainer` for each kind: hidden, `headless`, ticked by hand, and a real
//! child of the browser, for it shows dialogs over the UI it is in. It is there for its closures. Here those
//! are the kind's, and what a container does is [`ResourceActions`], which is made in no time. So what is left
//! to keep is the [`Provider`]: the listing of the folder, and the resources that were read out of it.
//!
//! No parsed behaviour, that is, but parsed values, and they are where they always are.
//!
//! # When it goes stale
//!
//! - **The value** of a file, when the listing has another time or size for that. That is the provider's to
//!   see, and [`Behaviors::poll`] has it look.
//! - **The provider**, when the folder gets one that everybody knows or loses it, as the browser's own menu
//!   and the resource panel do. Then there would be two over the same files, each with a value of its own.
//!   [`Behaviors::poll`] looks at that, too.
//! - **All of it**, when another folder is opened.
//!
//! The browser's own providers are known to their library without being listed, so that what is dragged out
//! of a folder nobody else has heard of is the resource that is shown there.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::editor::resource::{
    Provider, ResourceActions, ResourceHost, ResourceLibrary, ResourcePath,
};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::widget::UIElement;

/// `POLL_INTERVAL` of the containers — how many polls there are between two looks at the same folder.
const POLL_INTERVAL: usize = 20;

/// `Behavior` and `BuiltAgainst`.
struct Behavior {
    library: Rc<ResourceLibrary>,
    provider: Rc<Provider>,
    /// `registered` — the provider is one of the library's.
    is_listed: bool,
    /// `providersVersion` of the library, as of when that was so.
    library_version: Cell<u64>,
    /// The version of the provider the browser shows.
    shown: Cell<u64>,
}

/// `ResourceBehaviorCache`. See the module header.
#[derive(Default)]
pub struct Behaviors {
    folder: RefCell<PathBuf>,
    all: RefCell<Vec<Rc<Behavior>>>,
    polls: Cell<usize>,
}

impl Behaviors {
    /// `setDirectory` — forgets what there was, and is about that folder from now on.
    pub fn set_folder(&self, folder: &Path) {
        self.all.take();
        self.folder.replace(folder.to_owned());
    }

    /// `get` — for a kind, made if it was not asked for before.
    fn get(&self, library: &Rc<ResourceLibrary>) -> Rc<Behavior> {
        let all = self.all.borrow();
        let known = all.iter().find(|own| Rc::ptr_eq(&own.library, library));
        if let Some(known) = known {
            return Rc::clone(known);
        }
        drop(all);
        let folder = self.folder.borrow().clone();
        let listed = library.provider_of(&folder);
        let is_listed = listed.is_some();
        if let Some(listed) = &listed {
            // Nobody may have looked at it for a while.
            listed.refresh();
        }
        // One's own only where there is none: two over the same files would not agree.
        let provider = listed.unwrap_or_else(|| {
            let own = Provider::folder(&library.kind, &library.files, &folder);
            library.know(&own);
            own
        });
        let behavior = Rc::new(Behavior {
            library: Rc::clone(library),
            is_listed,
            library_version: Cell::new(library.version()),
            shown: Cell::new(provider.version()),
            provider,
        });
        self.all.borrow_mut().push(Rc::clone(&behavior));
        behavior
    }

    /// What can be done to the resources of a kind here. `owner` is where dialogs are shown.
    pub fn actions(
        &self,
        kit: &Toolkit,
        host: &Rc<dyn ResourceHost>,
        library: &Rc<ResourceLibrary>,
        owner: &UIElement,
    ) -> ResourceActions {
        let provider = &self.get(library).provider;
        ResourceActions::new(kit, host, library, provider, owner)
    }

    /// `pathOf` and `isLoaded` — the provider of a file that is directly in this folder, and its path there.
    /// `None` when it is known to be broken.
    pub fn find(
        &self,
        library: &Rc<ResourceLibrary>,
        file: &Path,
    ) -> Option<(Rc<Provider>, ResourcePath)> {
        if file.parent()? != *self.folder.borrow() {
            return None;
        }
        let provider = &self.get(library).provider;
        let path = ResourcePath::of_file(&library.files.mounts, file)?;
        provider.has(&path).then(|| (Rc::clone(provider), path))
    }

    /// Has all of them list the folder, for something that is about to be shown.
    pub fn refresh(&self) {
        for behavior in &*self.all.borrow() {
            behavior.provider.refresh();
        }
    }

    /// What there is now is shown.
    pub fn mark_shown(&self) {
        for behavior in &*self.all.borrow() {
            behavior.shown.set(behavior.provider.version());
        }
    }

    /// `tick` — true when something has to be shown again. Not all of them look at the disk in the same tick.
    pub fn poll(&self) -> bool {
        let turn = self.polls.get();
        self.polls.set((turn + 1) % POLL_INTERVAL);
        let all = self.all.borrow().clone();
        let is_current = |own: &Rc<Behavior>| {
            let version = own.library.version();
            if own.library_version.get() == version {
                return true;
            }
            own.library_version.set(version);
            let listed = own.library.provider_of(&self.folder.borrow());
            match listed {
                Some(listed) => own.is_listed && Rc::ptr_eq(&listed, &own.provider),
                None => !own.is_listed,
            }
        };
        let current: Vec<_> = all.iter().filter(|own| is_current(own)).cloned().collect();
        let mut has_changed = current.len() != all.len();
        for (index, behavior) in current.iter().enumerate() {
            if index % POLL_INTERVAL == turn {
                behavior.provider.refresh();
            }
            has_changed |= behavior.shown.get() != behavior.provider.version();
        }
        self.all.replace(current);
        has_changed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::editor::resource::ResourceKind;
    use crate::editor::resource::fixture::Folders;

    #[test]
    fn a_folder_has_one_provider_for_each_kind() {
        let folders = Folders::new("behavior");
        folders.resource("things/a.color.json", "color", json!(1));
        folders.write("things/broken.color.json", "{");
        let library = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        let behaviors = Behaviors::default();
        let things = folders.path("things");
        behaviors.set_folder(&things);
        let file = things.join("a.color.json");
        let (own, path) = behaviors.find(&library, &file).unwrap();
        assert_eq!(own.get(&path).as_deref(), Some(&json!(1)));
        assert!(Rc::ptr_eq(
            &library.get(&path).unwrap(),
            &own.get(&path).unwrap()
        ));
        assert!(
            behaviors
                .find(&library, &folders.path("a.color.json"))
                .is_none()
        );

        // One that turns out to be broken is shown as that.
        let broken = things.join("broken.color.json");
        let (_, path) = behaviors.find(&library, &broken).unwrap();
        assert!(!behaviors.poll());
        assert_eq!(own.get(&path), None);
        assert!(behaviors.poll() && behaviors.find(&library, &broken).is_none());
        behaviors.mark_shown();
        assert!(!behaviors.poll());

        // What everybody knows takes the place of its own.
        let listed = library.add_folder(&things).unwrap().unwrap();
        assert!(behaviors.poll() && !behaviors.poll());
        let (now, _) = behaviors.find(&library, &file).unwrap();
        assert!(Rc::ptr_eq(&now, &listed) && !Rc::ptr_eq(&now, &own));
        // Another folder is nothing to it.
        library.add_folder(&folders.path("other")).unwrap();
        assert!(!behaviors.poll());
        library.remove(&listed).unwrap();
        assert!(behaviors.poll());
        let (now, _) = behaviors.find(&library, &file).unwrap();
        assert!(!Rc::ptr_eq(&now, &listed));
    }

    #[test]
    fn the_disk_is_looked_at_now_and_then() {
        let folders = Folders::new("behavior-poll");
        folders.resource("things/a.color.json", "color", json!(1));
        let kinds = [ResourceKind::colors(), ResourceKind::textures()];
        let libraries = kinds.map(|kind| ResourceLibrary::new(kind, &folders.files));
        let behaviors = Behaviors::default();
        behaviors.set_folder(&folders.path("things"));
        let file = folders.path("things/b.texture.json");
        for library in &libraries {
            assert!(behaviors.find(library, &file).is_none());
        }
        folders.resource("things/b.texture.json", "texture", json!("empty"));
        let polls = (0..POLL_INTERVAL).filter(|_| behaviors.poll()).count();
        assert!(polls > 0);
        assert!(behaviors.find(&libraries[1], &file).is_some());
        behaviors.set_folder(&folders.path("other"));
        assert!(behaviors.find(&libraries[1], &file).is_none() && !behaviors.poll());
    }
}
