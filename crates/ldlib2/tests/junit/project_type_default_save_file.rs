//! `ProjectTypeDefaultSaveFileTest` — what a new project is called until somebody says.
//!
//! Not repeated: `new.test`, and `new_2.test` when the first two are taken, which
//! `editor::project::an_empty_project_is_saved_and_opened_again` has.
//!
//! `projectTypeCanSpecifyDefaultSaveFile` overrides the method and asserts that the override is called, which is the
//! language's to do. But its override asks where the projects of its type go, `getRootSavePath`, and that the
//! default asks so too is nowhere else.

use std::path::{Path, PathBuf};

use ldlib2::editor::project::{Project, ProjectType};
use ldlib2::utils::data::CompoundTag;

use crate::files::{TempDir, write};

/// `mock(IProject.class)`.
struct Empty;

impl Project for Empty {
    fn save(&self) -> CompoundTag {
        CompoundTag::new()
    }

    fn load(&mut self, _: &CompoundTag) {}
}

/// Has its projects in a folder of their own.
struct Kind;

impl ProjectType for Kind {
    fn name(&self) -> &str {
        "test"
    }

    fn suffix(&self) -> &str {
        ".test"
    }

    fn create(&self) -> Box<dyn Project> {
        Box::new(Empty)
    }

    fn save_folder(&self, _: &dyn Project, projects: &Path) -> PathBuf {
        projects.join("own")
    }
}

/// `projectTypeCanSpecifyDefaultSaveFile`.
#[test]
fn a_new_project_goes_where_its_type_has_them() {
    let temp = TempDir::new();
    let files = temp.assets(Vec::new(), &[]);
    let file = || Kind.default_save_file(&Empty, &temp.path(""), &files);
    assert_eq!(file(), temp.path("own/new.test"));
    // What is taken is asked there, and not in the folder around it.
    write(&temp.path("new.test"), "");
    assert_eq!(file(), temp.path("own/new.test"));
    write(&temp.path("own/new.test"), "");
    assert_eq!(file(), temp.path("own/new_1.test"));
}
