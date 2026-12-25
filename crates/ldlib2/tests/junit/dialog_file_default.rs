//! `DialogFileDefaultTest` — what a file dialog has picked when it opens.
//!
//! `FileDialogDefaults.resolve` gives a node and a text, which the dialog then shows. Here that is one step,
//! `FileBrowser::pick`, and it is private. So a dialog is opened, and asked what is picked in its tree and what is
//! in its field: see [`files`](crate::files).
//!
//! Not repeated, because `elements::file_dialog` has them: `createDefaultFileSelectsParentDirectoryAndPrefills…`
//! is in `something_new_gets_a_name_in_a_folder`, and `aPathIsInsideWhenAnyFolderHoldsIt` in
//! `several_folders_are_side_by_side` and `a_picker_takes_only_what_is_there_and_inside`.

use std::path::Path;

use ldlib2::gui::ui::elements::file_dialog::{FileRequest, suffix_filter};
use ldlib2::gui::ui::util::ITreeNode;

use crate::files::{Desk, TempDir, folder, write};

/// `selectorDefaultResolvesVisibleFileAndPrefillsPath`.
#[test]
fn a_file_that_is_there_is_picked_with_its_path() {
    let temp = TempDir::new();
    let file = temp.path("folder/image.png");
    write(&file, "content");
    let dialog = Desk::default().open(FileRequest {
        initial: Some(file.clone()),
        ..FileRequest::new(temp.path(""), true)
    });
    assert_eq!(dialog.picked(), Some(file.clone()));
    assert_eq!(Path::new(&dialog.text()), file);
}

/// `selectorDefaultFilteredOutDoesNotSelectOrPrefill`.
#[test]
fn a_file_that_is_not_shown_is_not_picked() {
    let temp = TempDir::new();
    let file = temp.path("filtered.tmp");
    write(&file, "content");
    let dialog = Desk::default().open(FileRequest {
        initial: Some(file),
        filter: Some(suffix_filter(&[".txt"])),
        ..FileRequest::new(temp.path(""), true)
    });
    assert_eq!((dialog.picked(), dialog.text()), (None, String::new()));
}

/// `createDefaultDirectorySelectsDirectoryAndLeavesFileNameEmpty`.
#[test]
fn a_folder_for_something_new_is_picked_without_a_name() {
    let temp = TempDir::new();
    let inner = folder(temp.path("folder"));
    let dialog = Desk::default().open(FileRequest {
        initial: Some(inner.clone()),
        ..FileRequest::new(temp.path(""), false)
    });
    assert_eq!(
        (dialog.picked(), dialog.text()),
        (Some(inner), String::new())
    );
}

/// `aDefaultIsFoundInWhicheverFolderHoldsIt`.
#[test]
fn a_default_is_found_in_whichever_folder_has_it() {
    let temp = TempDir::new();
    let [first, second] = ["first", "elsewhere/second"].map(|name| folder(temp.path(name)));
    let inner = folder(temp.path("elsewhere/second/inner"));
    let outside = folder(temp.path("elsewhere/outside"));
    let open = |initial| {
        Desk::default().open(FileRequest {
            roots: vec![first.clone(), second.clone()],
            initial: Some(initial),
            ..FileRequest::new(&first, false)
        })
    };
    let dialog = open(inner.join("new-file.json"));
    let node = dialog.node().unwrap();
    assert_eq!(*node.key(), inner);
    assert_eq!(node.depth(), 2, "under the second folder, not beside it");
    assert_eq!(dialog.text(), "new-file.json");
    assert_eq!(open(outside).picked(), None);
}
