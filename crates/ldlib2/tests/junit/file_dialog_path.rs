//! `FileDialogPathTest` — what somebody types into a file dialog, and where that leads.
//!
//! `FileDialogActions` is static functions on files. Here they are what a `FileBrowser` does, and its buttons are
//! pressed: "jump to" for `resolveTypedPath` and "open folder" for `navigationDirectory`.
//!
//! Java gives null for a path that is none, with a zero in it. There is no such null here: the path is looked for
//! and is not there, which the dialog says.
//!
//! Not repeated, because `elements::file_dialog` has them: `blankInputUsesCurrentDirectory`,
//! `saveDialogNameIsInsideTheOpenFolder`, `blankTargetIsTheOpenFolder` and `onlyPathsUnderTheRootAreWithin`, with
//! the quotes of `resolvesRelativeAndQuotedAbsolutePaths` and the half of `missingFileIsAcceptedOnlyForSave` that
//! is about saving.

use std::path::Path;
use std::slice::from_ref;

use ldlib2::gui::ui::elements::file_dialog::FileRequest;

use crate::files::{Desk, TempDir, folder, write};

const JUMP: &str = ".__file-dialog_jump-to__";
const SHOW: &str = ".__file-dialog_open-folder__";

/// `resolvesRelativeAndQuotedAbsolutePaths`: `child/..` is the folder itself.
#[test]
fn a_path_that_goes_down_and_up_again_is_where_it_ends() {
    let temp = TempDir::new();
    let (root, child) = (temp.path(""), folder(temp.path("child")));
    let dialog = Desk::default().open(FileRequest::new(&root, true));
    dialog.type_in(&child.to_string_lossy());
    dialog.press(JUMP);
    assert_eq!(dialog.picked(), Some(child.clone()));
    dialog.type_in(&child.join("..").to_string_lossy());
    dialog.press(JUMP);
    assert_eq!((dialog.picked(), dialog.count()), (Some(root), 1));
}

/// `fileInputNavigatesToItsParent`, and that a picker has no use for a file that is missing, of
/// `missingFileIsAcceptedOnlyForSave`.
#[test]
fn the_folder_of_a_file_is_shown_if_the_file_is_there() {
    let temp = TempDir::new();
    let (root, file) = (temp.path(""), temp.path("effect.fxproj"));
    write(&file, "");
    let desk = Desk::default();
    let dialog = desk.open(FileRequest::new(&root, true));
    for path in [&file, &root] {
        dialog.type_in(&path.to_string_lossy());
        dialog.press(SHOW);
        assert_eq!(desk.shown.take(), from_ref(&root), "{path:?}");
    }
    dialog.type_in(&temp.path("new.fxproj").to_string_lossy());
    dialog.press(SHOW);
    assert!(desk.shown.take().is_empty());
    assert_eq!(dialog.count(), 2, "and it says so");
}

/// `pickerPathIsRelativeToTheWorkingDirectory`: the tree spells its files as the root is spelled, so what is in
/// the field may be from where the game runs, which for a test is the folder of the crate.
#[test]
fn a_picker_reads_a_path_from_where_the_game_runs() {
    let dialog = Desk::default().open(FileRequest::new("src", true));
    dialog.type_in("./src/math");
    dialog.press(JUMP);
    assert_eq!(
        dialog.picked().as_deref(),
        Some(&*Path::new("src").join("math"))
    );
    assert_eq!(dialog.count(), 1);
}

/// `invalidPathReturnsNoTarget` and `unrepresentableNameIsJudgedBySpelling`.
#[test]
fn a_name_no_disk_can_have_is_not_there() {
    let temp = TempDir::new();
    let desk = Desk::default();
    let dialog = desk.open(FileRequest::new(temp.path(""), true));
    dialog.type_in(&temp.path("bad\0name").to_string_lossy());
    dialog.press(JUMP);
    assert_eq!((dialog.picked(), dialog.count()), (None, 2));
    dialog.press(SHOW);
    assert!(desk.shown.take().is_empty());
}
