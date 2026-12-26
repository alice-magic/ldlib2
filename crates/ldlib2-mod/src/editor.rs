//! `/ldlib2_editor` — the library's UI editor, in the game.
//!
//! [`gui::editor`](ldlib2::gui::editor) is a whole editor: a dock, a file menu, an inspector, a resource strip,
//! undo, and a canvas that runs what it is editing. None of it needs the game beyond a clock and a font, so
//! all this does is hand it a [`Client`] and open it as a screen.
//!
//! # What it cannot do here
//!
//! - **Remember anything.** An editor keeps its layout, its open projects and its settings in files under the
//!   game's folder, through [`EditorStore`], which reads and writes with `std::fs`. A wasm has no folder, so
//!   every read comes back empty and every write fails, and the editor starts as new each time. Making the
//!   paths real means giving [`FileUtility`](ldlib2::utils::files::FileUtility) the game's
//!   [`ConfigFiles`](mod_api::ConfigHost) instead of `std::fs`.
//! - **Browse resources.** [`EditorOptions::browser`] defaults to nothing, so the strip on the right is empty.
//!   A browser lists folders, and there are none.
//! - **Draw an icon.** Icons are textures from an atlas, and [`GameHost`](crate::host::GameHost) stubs images.
//!   The buttons are there and blank.

use std::path::Path;
use std::rc::Rc;

use ldlib2::client::commands::Command;
use ldlib2::client::Client;
use ldlib2::editor::ui::shell::{Editor, EditorOptions};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::gui::editor;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::utils::assets::{AssetFiles, AssetMounts, PackAssets};

/// What the screen test is called.
pub const NAME: &str = "editor";

/// Where an editor would keep its files, had a wasm one. Relative to the game's folder, as [`EditorStore`]
/// takes it.
const FOLDER: &str = "config/ldlib2";

/// Adds the editor as a screen test, and `/ldlib2_editor` to open it.
pub fn install(client: &mut Client) {
    client.add_screen_test(NAME, make);
    client.commands.add(Command::leaf(
        "ldlib2_editor",
        |client: &mut Client| {
            let is_open = client.open_screen_test(NAME);
            is_open
                .then(String::new)
                .ok_or_else(|| "the editor could not be made".to_owned())
        },
    ));
}

/// The editor, with an XML project open in it — the one the library's own tests open.
fn make(client: &Client) -> UIElement {
    let files = Rc::new(AssetFiles {
        mounts: AssetMounts::new(Path::new(FOLDER)),
        packs: PackAssets::default(),
    });
    let store = EditorStore::new(FOLDER, &files);
    // `options` adds the XML project type, so `project_types[0]` is that one.
    let options = editor::options(EditorOptions::new("ui", store));
    let kind = Rc::clone(&options.project_types[0]);
    let element = client.kit.element(Editor::new(&client.kit, options));
    if let Some(editor) = element.widget::<Editor>() {
        // Shows the project as a view in the middle, which is what makes this an editor of UIs rather than of
        // nothing. It has to come before `load_project`: the view is added while the project opens.
        editor::install(editor, &client.editor_tools());
        editor.load_project(&kind, kind.new_project(), None);
    }
    element
}

#[cfg(test)]
mod tests {
    use ldlib2::gui::editor::xml::XmlView;
    use ldlib2::utils::Rng;

    use super::*;
    use crate::host::GameHost;

    /// A client with nothing read into it. There are no files to read here either.
    fn client() -> Client {
        let mut client = Client::new(GameHost::default(), Rng::from_seed(0));
        client.reload();
        client
    }

    #[test]
    fn the_editor_opens_with_a_project_in_it() {
        let client = client();
        let element = make(&client);
        let editor = element.widget::<Editor>().unwrap();
        assert!(editor.project().is_some(), "no project was opened");
        assert!(!editor.all_views().is_empty(), "no view was added");
    }

    #[test]
    fn the_xml_view_is_made_of_the_project() {
        let client = client();
        let element = make(&client);
        assert!(
            element.flatten().iter().any(|view| view.widget::<XmlView>().is_some()),
            "no XML view was made"
        );
    }

    #[test]
    fn the_command_and_the_screen_test_are_there() {
        let mut client = client();
        install(&mut client);
        assert!(client.commands.names().contains(&"ldlib2_editor".to_owned()));
        assert!(client.screen_tests().contains(&NAME.to_owned()));
        // And opening it makes a screen, which is the same element `make` makes.
        assert!(client.open_screen_test(NAME));
        assert!(client.screen().is_some());
    }
}
