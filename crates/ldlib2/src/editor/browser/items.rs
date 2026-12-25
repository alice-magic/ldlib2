//! `AssetBrowser.GridEntry`, `accepts`, `sortEntries` and `createThumbnail` — which files are shown, in which
//! order, and as what. Decided from a listing, without asking the disk about any of them.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use serde_json::Value;

use crate::editor::resource::{GridItem, ResourceLibrary};
use crate::gui::ui::style::values::Texture;

/// `AssetBrowser.SortMode` — by what files are sorted. Folders are first whatever it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    /// `NAME`.
    #[default]
    Name,
    /// `TYPE`, and those of one type by name.
    Type,
    /// `SIZE`.
    Size,
    /// `MODIFIED`.
    Modified,
}

impl SortBy {
    /// All of them with their translation keys, as the menu has them.
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Name, "editor.assets.sort_name"),
        (Self::Type, "editor.assets.sort_type"),
        (Self::Size, "editor.assets.sort_size"),
        (Self::Modified, "editor.assets.sort_modified"),
    ];
}

/// What a file is to the editor.
#[derive(Clone)]
pub enum AssetKind {
    /// A folder.
    Folder,
    /// One of the resources of this kind, going by its name.
    Resource(Rc<ResourceLibrary>),
    /// A project of some type.
    Project,
    /// Anything else.
    Other,
}

impl PartialEq for AssetKind {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Resource(own), Self::Resource(other)) => Rc::ptr_eq(own, other),
            (Self::Folder, Self::Folder)
            | (Self::Project, Self::Project)
            | (Self::Other, Self::Other) => true,
            _ => false,
        }
    }
}

/// `GridEntry` — a file, and all its cell shows.
#[derive(Clone, PartialEq)]
pub struct AssetItem {
    /// As it is in the folder, though it may only be in a pack.
    pub file: PathBuf,
    /// `displayNameOf` — a resource without its suffix.
    pub name: String,
    /// What it is.
    pub kind: AssetKind,
    /// `typeNameOf` — what it is sorted by.
    pub type_name: String,
    /// In bytes.
    pub size: u64,
    /// `lastModified`.
    pub modified: SystemTime,
    /// `packed` — only a pack has it.
    pub is_packed: bool,
    /// What it is a picture of, if it has no `value`.
    pub icon: Texture,
    /// The resource itself, for its kind to make a picture of.
    pub value: Option<Rc<Value>>,
    /// What is said while the pointer is on it.
    pub tooltips: Vec<String>,
}

impl AssetItem {
    /// `directory`.
    pub fn is_folder(&self) -> bool {
        matches!(self.kind, AssetKind::Folder)
    }
}

impl GridItem for AssetItem {
    type Key = PathBuf;

    fn key(&self) -> &PathBuf {
        &self.file
    }

    fn name(&self) -> &str {
        &self.name
    }
}

/// `showAllFiles`, `searchFilter`, `typeFilter`, `sortMode` and `sortAscending` — what the toolbar is set to.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetFilter {
    /// Whether files the editor cannot do anything with are shown, too.
    pub shows_all: bool,
    /// What has to be in the name, in lower case.
    pub query: String,
    /// The names of the kinds of resources that are shown. With none in it all are.
    pub kinds: BTreeSet<String>,
    /// By what they are sorted.
    pub sort: SortBy,
    /// And which way.
    pub is_ascending: bool,
}

impl Default for AssetFilter {
    fn default() -> Self {
        Self {
            shows_all: false,
            query: String::new(),
            kinds: BTreeSet::new(),
            sort: SortBy::default(),
            is_ascending: true,
        }
    }
}

impl AssetFilter {
    /// `accepts` — whether a file is shown.
    ///
    /// Folders always are, or one could not get to what is in them. A project is something of the editor's
    /// like a resource is, so it is shown with those; but it is of no kind of resource, and is not when only
    /// some of those are wanted.
    pub fn accepts(&self, item: &AssetItem) -> bool {
        let is_kind_wanted = match &item.kind {
            AssetKind::Folder => return true,
            AssetKind::Resource(own) => {
                self.kinds.is_empty() || self.kinds.contains(&own.kind.name)
            }
            AssetKind::Project => self.kinds.is_empty(),
            AssetKind::Other => self.kinds.is_empty() && self.shows_all,
        };
        is_kind_wanted && item.name.to_lowercase().contains(&self.query)
    }

    /// `toggleTypeFilter`.
    pub fn toggle_kind(&mut self, kind: &str) {
        if !self.kinds.remove(kind) {
            self.kinds.insert(kind.to_owned());
        }
    }

    /// `sortEntries`. Two that are alike in what they are sorted by are in the order of their names, which
    /// in Java is that of the disk.
    pub fn sort(&self, items: &mut [AssetItem]) {
        let by_name = |a: &AssetItem, b: &AssetItem| {
            let name = |item: &AssetItem| (item.name.to_lowercase(), item.file.clone());
            name(a).cmp(&name(b))
        };
        let by = |a: &AssetItem, b: &AssetItem| match self.sort {
            SortBy::Name => Ordering::Equal,
            SortBy::Type => {
                let type_name = |item: &AssetItem| item.type_name.to_lowercase();
                type_name(a).cmp(&type_name(b))
            }
            SortBy::Size => a.size.cmp(&b.size),
            SortBy::Modified => a.modified.cmp(&b.modified),
        };
        items.sort_by(|a, b| {
            let order = by(a, b).then_with(|| by_name(a, b));
            let order = if self.is_ascending {
                order
            } else {
                order.reverse()
            };
            b.is_folder().cmp(&a.is_folder()).then(order)
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::editor::resource::fixture::Folders;
    use crate::editor::resource::{ResourceKind, ResourceLibrary};

    fn item(name: &str, kind: AssetKind, size: u64, age: u64) -> AssetItem {
        AssetItem {
            file: PathBuf::from(name),
            name: name.to_owned(),
            kind,
            type_name: name.rsplit('.').next().unwrap().to_owned(),
            size,
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000 - age),
            is_packed: false,
            icon: Texture::default(),
            value: None,
            tooltips: Vec::new(),
        }
    }

    #[test]
    fn folders_come_first_however_files_are_sorted() {
        let files = || {
            vec![
                item("b.txt", AssetKind::Other, 10, 5),
                item("Sub", AssetKind::Folder, 0, 1),
                item("C.png", AssetKind::Other, 30, 1),
                item("a.txt", AssetKind::Other, 10, 9),
                item("another", AssetKind::Folder, 0, 9),
            ]
        };
        let sorted = |sort, is_ascending| {
            let mut files = files();
            let filter = AssetFilter {
                sort,
                is_ascending,
                ..AssetFilter::default()
            };
            filter.sort(&mut files);
            let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
            names.join(" ")
        };
        assert_eq!(sorted(SortBy::Name, true), "another Sub a.txt b.txt C.png");
        assert_eq!(sorted(SortBy::Name, false), "Sub another C.png b.txt a.txt");
        assert_eq!(sorted(SortBy::Type, true), "another Sub C.png a.txt b.txt");
        assert_eq!(sorted(SortBy::Size, false), "Sub another C.png b.txt a.txt");
        assert_eq!(
            sorted(SortBy::Modified, true),
            "another Sub a.txt b.txt C.png"
        );
        let mut nothing = [];
        AssetFilter::default().sort(&mut nothing);
    }

    #[test]
    fn what_the_editor_has_no_use_for_is_hidden_at_first() {
        let folders = Folders::new("filter");
        let library = |kind| AssetKind::Resource(ResourceLibrary::new(kind, &folders.files));
        let files = [
            item("sub", AssetKind::Folder, 0, 0),
            item("red", library(ResourceKind::colors()), 0, 0),
            item("Bread", library(ResourceKind::textures()), 0, 0),
            item("old.proj", AssetKind::Project, 0, 0),
            item("read.txt", AssetKind::Other, 0, 0),
        ];
        let shown = |filter: &AssetFilter| {
            let shown = files.iter().filter(|file| filter.accepts(file));
            let shown: Vec<_> = shown.map(|file| file.name.as_str()).collect();
            shown.join(" ")
        };
        let mut filter = AssetFilter::default();
        assert_eq!(shown(&filter), "sub red Bread old.proj");
        filter.shows_all = true;
        assert_eq!(shown(&filter), "sub red Bread old.proj read.txt");
        filter.query = "rea".to_owned();
        assert_eq!(shown(&filter), "sub Bread read.txt");
        filter.query.clear();
        filter.toggle_kind("color");
        assert_eq!(shown(&filter), "sub red");
        filter.toggle_kind("texture");
        assert_eq!(shown(&filter), "sub red Bread");
        filter.toggle_kind("color");
        filter.toggle_kind("texture");
        assert_eq!(shown(&filter), "sub red Bread old.proj read.txt");
    }
}
