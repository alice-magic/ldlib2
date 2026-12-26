//! `/ldlib2_editor` — the library's UI editor, in the game.
//!
//! [`gui::editor`](ldlib2::gui::editor) is a whole editor: a dock, a file menu, an inspector, a resource strip,
//! undo, and a canvas that runs what it is editing. None of it needs the game beyond a clock and a font, so
//! all this does is hand it a [`Client`] and open it as a screen.
//!
//! # What it is given
//!
//! - **A resource browser**, rooted at the game's `ldlib2/assets`, so the strip on the right lists the folders
//!   and the files there. A UI among them opens in a view of its own, and saving there saves the resource.
//! - **The four kinds of resources** a project has — colors, textures, renderers and UIs — each reading the
//!   game's files. That is what fills the tabs of the strip.
//!
//! # What it cannot do here
//!
//! - **Packs.** [`PackAssets::default`] holds no layers, so nothing a mod or a resource pack ships is in the
//!   browser. What it lists is the game's own folder.
//!
//! What it *can* do is remember: its layout, its open projects and its `EditorSettings` are read and written
//! through [`files`](crate::files), which gives [`FileUtility`](ldlib2::utils::files::FileUtility) the game's
//! [`ConfigFiles`](mod_api::ConfigHost) in place of `std::fs`.

use std::path::Path;
use std::rc::Rc;

use ldlib2::client::commands::Command;
use ldlib2::client::Client;
use ldlib2::editor::browser::AssetBrowser;
use ldlib2::editor::resource::{ResourceKind, ResourceLibrary, Resources};
use ldlib2::editor::ui::resource_host::EditorResources;
use ldlib2::editor::ui::shell::{Editor, EditorOptions, ProjectEvent};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::gui::editor;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::utils::assets::{AssetFiles, AssetMounts, PackAssets};

/// What the screen test is called.
pub const NAME: &str = "editor";

/// Where an editor keeps its files. Relative to the game's folder, as [`EditorStore`] takes it, and the same
/// folder [`ConfigFiles`](mod_api::ConfigHost) roots at — see [`files`](crate::files).
const FOLDER: &str = crate::files::FOLDER;

/// Where projects are, from the game's folder. [`EditorStore::projects_folder`](
/// ldlib2::editor::ui::store::EditorStore::projects_folder) adds the game's folder to this, and so does
/// [`AssetBrowser`], which is why this is what it is given.
const PROJECTS: &str = "ldlib2/assets";

/// Adds the editor as a screen test, and `/ldlib2_editor` to open it — and, when it is already open, to
/// close it. Closing is the way a layout is saved: [`Editor::close`] ends the project, and ending one writes
/// down where its panes were. Opening alone never does.
pub fn install(client: &mut Client) {
    client.add_screen_test(NAME, make);
    client.commands.add(Command::leaf("ldlib2_editor", |client: &mut Client| {
        let editor = client.screen().and_then(|ui| ui.root().widget::<Editor>());
        if let Some(editor) = editor {
            // `exit`, not `close`: this editor is a screen, and `close` goes through a window it is not in.
            editor.exit(None);
            return Ok(String::new());
        }
        client
            .open_screen_test(NAME)
            .then(String::new)
            .ok_or_else(|| "the editor could not be made".to_owned())
    }));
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

    // The browser comes before the editor, for the strip asks for its element while it is made. An element is
    // in one place, so every editor has a browser of its own, and it is told which editor it is in by way of
    // an [`EditorResources`] — which is made before either, for the browser takes one.
    let resources = resources(&client.kit, &files);
    let host = EditorResources::new(&client.kit);
    let told = host.as_host();
    let browser = AssetBrowser::new(
        &client.kit,
        &told,
        &files,
        resources.clone(),
        Path::new(PROJECTS),
    );
    let options = EditorOptions {
        browser: Rc::new(client.kit.element(browser)),
        ..options
    };

    let kind = Rc::clone(&options.project_types[0]);
    let element = client.kit.element(Editor::new(&client.kit, options));
    host.attach(&element);

    let tools = client.editor_tools();
    // A UI among the resources opens in a view that saves what is edited back into it.
    let opening = tools.clone();
    host.on_open("ui", move |resource| editor::template_view(&opening, resource));

    if let Some(editor) = element.widget::<Editor>() {
        // Shows the project as a view in the middle, which is what makes this an editor of UIs rather than of
        // nothing. It has to come before `load_project`: the view is added while the project opens.
        editor::install(editor, &tools);
        let loading = Rc::clone(&host);
        editor.on_project(move |_, _, event| {
            if event == ProjectEvent::Opened {
                loading.load(&resources);
            }
        });
        editor.load_project(&kind, kind.new_project(), None);
    }
    element
}

/// The kinds of resources a project has, each reading the game's files. Java loops over them in
/// `loadProject`; a project here has these four.
///
/// Each writes its own settings on the way, which is what makes the assets folder: a wasm has no
/// `create_dir_all`, and [`AssetBrowser`] shows nothing of a folder that is not there.
fn resources(kit: &Toolkit, files: &Rc<AssetFiles>) -> Resources {
    let mut resources = Resources::default();
    for kind in [
        ResourceKind::colors(),
        ResourceKind::textures(),
        ResourceKind::renderers(),
        ResourceKind::uis(kit),
    ] {
        let library = ResourceLibrary::new(kind, files);
        let _ = library.save_settings();
        let _ = resources.add(&library);
    }
    resources
}

#[cfg(test)]
mod tests {
    use ldlib2::editor::ui::resource_view::ResourceView;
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

    /// The strip on the right is a browser and the project's resources, which is what makes it not empty.
    #[test]
    fn the_strip_browses_the_assets_folder_and_has_the_resources() {
        let client = client();
        let element = make(&client);
        let editor = element.widget::<Editor>().unwrap();
        let strip = editor.resources.widget::<ResourceView>().unwrap();

        let folder = strip.browser().folder().expect("the browser has no folder");
        assert!(
            folder.ends_with(Path::new("ldlib2").join("assets")),
            "the browser is not in the assets folder: {}",
            folder.display()
        );

        // And it has something to show: the kinds' own settings are written there, which is what makes the
        // folder at all, a wasm having no `create_dir_all`.
        let every = element.flatten();
        let browser = every
            .iter()
            .find_map(|view| view.widget::<AssetBrowser>())
            .expect("no asset browser was made");
        browser.refresh();
        let shown: Vec<_> = browser
            .shown()
            .iter()
            .filter_map(|file| file.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        assert!(
            shown.iter().any(|name| name == "ldlib2"),
            "the assets folder shows nothing: {shown:?}"
        );

        let names = strip.names();
        for kind in ["color", "texture", "renderer", "ui"] {
            assert!(names.contains(&kind.to_owned()), "no {kind} tab in {names:?}");
        }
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

    /// The command opens the editor, and closes it again. The project here was never saved, so closing asks
    /// about it first and the editor stays until that is answered — the work is not dropped by a second
    /// `/ldlib2_editor`.
    #[test]
    fn the_command_closes_the_editor_it_opened() {
        let mut client = client();
        install(&mut client);
        let commands = client.commands.clone();
        commands.run(&mut client, "ldlib2_editor").expect("it opened");
        assert!(client.screen().expect("a screen").root().widget::<Editor>().is_some());

        commands.run(&mut client, "ldlib2_editor").expect("it closed");
        let asked = client.screen().expect("a screen");
        let editor = asked.root().widget::<Editor>().expect("the editor");
        assert!(editor.project().is_some(), "closing dropped the project");
        assert!(editor.is_project_dirty(), "a project never saved is not dirty");
    }
}
