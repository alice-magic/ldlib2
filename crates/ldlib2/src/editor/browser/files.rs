//! `FileOps` — copying and moving files between folders, some of which are only in a pack.
//!
//! Java has these twice, for those of the file dialog are private. The checks and the deleting are the
//! [file dialog's](crate::gui::ui::elements::file_dialog) here, too, and what only the browser does is below.
//! The prompts are with the [browser](super), which has the element to show them over.
//!
//! **Deviation.** A linked folder inside of one that is copied is left out, or one that leads back up would
//! never end.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::gui::ui::elements::file_dialog::{canonical, delete, is_taken, name_of};
use crate::utils::assets::AssetFiles;
use crate::utils::files::FileUtility;

/// `uniqueTarget` — a file in `folder` called `name`, or `name (1)` and so on before all of its suffixes, that
/// nothing is at. Nor in a pack: a copy does not lie over what a mod has by accident.
pub fn unique_target(files: &AssetFiles, folder: &Path, name: &str) -> PathBuf {
    let (base, suffix) = match name.find('.') {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    let mut target = folder.join(name);
    let mut count = 0;
    while is_taken(files, &target) {
        count += 1;
        target = folder.join(format!("{base} ({count}){suffix}"));
    }
    target
}

/// `isDescendant` — whether `file` is `ancestor` or in it, with links followed.
pub fn is_descendant(file: &Path, ancestor: &Path) -> bool {
    canonical(file).starts_with(canonical(ancestor))
}

/// `AssetFiles.isDirectory`.
pub fn is_folder(files: &AssetFiles, path: &Path) -> bool {
    files.locate(path).is_some_and(|path| path.is_dir())
}

/// `copyInto` — copies a file, or a folder with all that is in it, and says where the copy is. What only a
/// pack has is copied out of that.
///
/// # Errors
///
/// When there is no such file or folder, one is in the other, or something cannot be written. What was
/// copied until then stays.
pub fn copy_into(files: &AssetFiles, file: &Path, folder: &Path) -> io::Result<PathBuf> {
    if files.locate(file).is_none() || !is_folder(files, folder) {
        return Err(ErrorKind::NotFound.into());
    }
    if is_descendant(folder, file) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let target = unique_target(files, folder, &name_of(file));
    copy(files, file, &target)?;
    Ok(target)
}

fn copy(files: &AssetFiles, file: &Path, target: &Path) -> io::Result<()> {
    let found = files.locate(file).ok_or(ErrorKind::NotFound)?;
    if found.is_dir() {
        fs::create_dir_all(target)?;
        for listed in files.list(file) {
            let inner = listed.entry.path;
            let is_linked = listed.entry.is_dir && inner.is_symlink();
            if let Some(name) = inner.file_name().filter(|_| !is_linked) {
                copy(files, &inner, &target.join(name))?;
            }
        }
        return Ok(());
    }
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::copy(found, target).map(drop)
}

/// `override` — puts a copy of what only a pack has where one's own would be. That is read from then on, and
/// can be changed. Deleting it brings the other back.
///
/// # Errors
///
/// When it is no file of a pack, or cannot be written.
pub fn override_packed(files: &AssetFiles, file: &Path) -> io::Result<()> {
    if !files.is_packed(file) || is_folder(files, file) {
        return Err(ErrorKind::InvalidInput.into());
    }
    copy(files, file, file)
}

/// `moveInto` — moves a file or a folder, and says where it is.
///
/// # Errors
///
/// When it is there already, would be in itself, or cannot be moved.
pub fn move_into(files: &AssetFiles, file: &Path, folder: &Path) -> io::Result<PathBuf> {
    if !file.exists() || !is_folder(files, folder) {
        return Err(ErrorKind::NotFound.into());
    }
    if is_descendant(folder, file) || file.parent() == Some(folder) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let target = unique_target(files, folder, &name_of(file));
    // One that only a pack has is not there yet.
    fs::create_dir_all(folder)?;
    match fs::rename(file, &target) {
        // To another disk it is a copy. Nothing is deleted that this would leave out.
        Err(error) if error.kind() == ErrorKind::CrossesDevices && !has_linked_folder(file) => {
            copy(files, file, &target)?;
            if !delete(file) {
                return Err(ErrorKind::PermissionDenied.into());
            }
        }
        done => done?,
    }
    Ok(target)
}

/// Whether there is something in a folder that [`copy`] does not copy.
fn has_linked_folder(folder: &Path) -> bool {
    FileUtility::list_directory(folder)
        .iter()
        .any(|entry| entry.is_dir && (entry.path.is_symlink() || has_linked_folder(&entry.path)))
}

/// Puts back what [`move_into`] moved: to the very place it was at if that is free, though a pack may have
/// something there that shows again. Says where it is, which is beside that if somebody took the place.
///
/// # Errors
///
/// Those of [`move_into`].
pub fn move_back(files: &AssetFiles, from: &Path, to: &Path) -> io::Result<PathBuf> {
    let is_free = !to.exists() && !to.is_symlink();
    if is_free && fs::rename(from, to).is_ok() {
        return Ok(to.to_owned());
    }
    let folder = to.parent().ok_or(ErrorKind::NotFound)?;
    move_into(files, from, folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::resource::fixture::Folders;

    fn read(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn a_copy_gets_a_name_that_is_free() {
        let folders = Folders::new("copy-file");
        folders.write("a.color.json", "1");
        folders.write("sub/deep/b.txt", "2");
        let files = &folders.files;
        let to = |name: &str| copy_into(files, &folders.path(name), &folders.path("sub")).unwrap();
        assert_eq!(to("a.color.json"), folders.path("sub/a.color.json"));
        assert_eq!(to("a.color.json"), folders.path("sub/a (1).color.json"));
        let whole = copy_into(files, &folders.path("sub"), &folders.path(""));
        assert_eq!(whole.unwrap(), folders.path("sub (1)"));
        assert_eq!(read(folders.path("sub (1)/deep/b.txt")), "2");
        for (file, folder) in [("sub", "sub/deep"), ("nobody", "sub"), ("sub", "nowhere")] {
            let copied = copy_into(files, &folders.path(file), &folders.path(folder));
            assert!(copied.is_err(), "{file} into {folder}");
        }
        assert!(!folders.path("sub/deep/sub").exists());
    }

    #[test]
    fn a_move_can_be_taken_back() {
        let folders = Folders::new("move-file");
        folders.write("a.txt", "1");
        folders.write("sub/a.txt", "2");
        let (files, a) = (&folders.files, folders.path("a.txt"));
        let moved = move_into(files, &a, &folders.path("sub")).unwrap();
        assert_eq!(moved, folders.path("sub/a (1).txt"));
        assert!(!a.exists());
        move_back(files, &moved, &a).unwrap();
        assert_eq!((read(a.clone()), moved.exists()), ("1".to_owned(), false));
        for (file, folder) in [("sub", "sub"), ("a.txt", ""), ("sub", "sub/a.txt")] {
            let moved = move_into(files, &folders.path(file), &folders.path(folder));
            assert!(moved.is_err(), "{file} into {folder}");
        }
        // Somebody else is there now.
        let moved = move_into(files, &a, &folders.path("sub")).unwrap();
        folders.write("a.txt", "3");
        let back = move_back(files, &moved, &a).unwrap();
        assert_eq!(
            (back.clone(), read(back)),
            (folders.path("a (1).txt"), "1".to_owned())
        );
        assert_eq!(read(a), "3");
        assert!(!has_linked_folder(&folders.path("")));
    }

    #[test]
    fn what_a_pack_has_is_copied_out_of_it() {
        let folders = Folders::with_pack("override", &["color"]);
        folders.write("pack/demo/x/a.color.json", "packed");
        let files = folders.packed();
        let own = folders.path("ldlib2/assets/demo/x/a.color.json");
        let folder = own.parent().unwrap().to_owned();
        assert!(override_packed(&files, &folder).is_err(), "not a folder");
        let copied = copy_into(&files, &own, &folder).unwrap();
        assert_eq!(copied, folder.join("a (1).color.json"), "not over it");
        override_packed(&files, &own).unwrap();
        assert_eq!(read(own.clone()), "packed");
        assert!(override_packed(&files, &own).is_err(), "it is ours already");
        assert!(delete(&own) && files.is_packed(&own));
    }
}
