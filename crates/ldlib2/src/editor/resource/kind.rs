//! `Resource` and the four there are of it: `ColorsResource`, `TexturesResource`, `UIResource` with its
//! `UIResourceProviderContainer`, and `IRendererResource`.
//!
//! # A description, and not a class for each
//!
//! In Java a kind of resource is a subclass. It says what it is called, reads and writes its type, and
//! then overrides `createResourceProviderContainer`, which sets a dozen closures on a widget. None of
//! them has any state. So a kind is what those methods return, [`ResourceKind`], and the widget is told
//! about it. A mod's own kind is another value of it, and a graph is one, too.
//!
//! Resources are [`Value`]s, as everything that is saved here is. That takes the type parameter out of
//! every class that had it, and `serializeResource` with it: what is left of the two is
//! [`ResourceKind::read`], which says whether something out of a file is one of these.
//!
//! # What was dropped
//!
//! - The menus over `LDLib2Registries.GUI_TEXTURES` and `RENDERERS`. The textures are the shapes a
//!   [`Texture`] can have, which are known. Renderers are the game's: it adds its own to
//!   [`ResourceKind::presets`].
//! - `IRendererResource.onPrepareTextureAtlas` and `onAdditionalModel`, which tell the renderers there are
//!   that the game loads its models, and the reload of all resource packs after an import. The game has
//!   the values from [`ResourceLibrary::entries`], and its reload ends in [`ResourceLibrary::refresh`].
//! - Texts, animations and stacks as textures. A stylesheet has no word for them, and so neither has a
//!   [`Texture`].
//!
//! # Deviations
//!
//! - What cannot be read as a resource of its kind is broken, and shown as that. In Java it is white, or
//!   the missing texture, and the next edit writes that over it.
//! - A kind without anything built in has no provider for it. In Java there is one, with nothing in it.
//! - What there is to make a new resource from is in one place of the menu, however many there are.
//!
//! [`ResourceLibrary::entries`]: super::library::ResourceLibrary::entries
//! [`ResourceLibrary::refresh`]: super::library::ResourceLibrary::refresh

use std::cell::RefCell;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::path::ResourcePath;
use crate::configurator::core::Editor;
use crate::configurator::ui::pictures::level_with;
use crate::gui::texture::MISSING_IMAGE;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::scene::{Scene, SceneOptions};
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::style::engine::StylesheetManager;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::template::UITemplate;
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{Plain, UIElement};
use crate::utils::data::BlockPos;
use crate::utils::files::FileUtility;

const FULL: Length = Length::Percent(100.0);

/// `ColorPattern`, by `colorName`.
const COLORS: [(&str, u32); 40] = [
    ("white", 0xffff_ffff),
    ("transparent white", 0x88ff_ffff),
    ("black", 0xff22_2222),
    ("transparent black", 0x4422_2222),
    ("seal black", 0xff31_3638),
    ("transparent seal black", 0x8831_3638),
    ("gray", 0xff66_6666),
    ("transparent gray", 0x6666_6666),
    ("dark gray", 0xff44_4444),
    ("transparent dark gray", 0x4444_4444),
    ("light gray", 0xffaa_aaaa),
    ("transparent light gray", 0x88aa_aaaa),
    ("green", 0xff33_ff00),
    ("transparent green", 0x8833_ff00),
    ("red", 0xff9d_0122),
    ("transparent red", 0x889d_0122),
    ("bright red", 0xffff_0000),
    ("transparent bright red", 0x88ff_0000),
    ("yellow", 0xffff_ff33),
    ("transparent yellow", 0x88ff_ff33),
    ("bright cyan", 0xff00_ffff),
    ("cyan", 0xff33_7777),
    ("transparent cyan", 0x8833_7777),
    ("purple", 0xff99_33ff),
    ("transparent purple", 0x8899_33ff),
    ("pink", 0xffff_33ff),
    ("transparent pink", 0x88ff_33ff),
    ("blue", 0xff48_52ff),
    ("transparent blue", 0x8848_52ff),
    ("orange", 0xffff_8800),
    ("transparent orange", 0x88ff_8800),
    ("brown", 0xffaa_7744),
    ("transparent brown", 0x88aa_7744),
    ("lime", 0xff77_aa44),
    ("transparent lime", 0x8877_aa44),
    ("magenta", 0xffaa_44aa),
    ("transparent magenta", 0x88aa_44aa),
    ("light blue", 0xff44_aaff),
    ("transparent light blue", 0x8844_aaff),
    ("slate plum", 0xff47_434f),
];

/// `LDLib2Registries.GUI_TEXTURES` — the name of each, and what a new one is.
const TEXTURES: [(&str, &str); 8] = [
    ("color_rect_texture", "#4f0ffddf"),
    ("color_border_texture", "border(-2, #4f0ffddf)"),
    ("rect_texture", "rect(#ffffffff, 0 0 0 0, 0, #ff000000, 8)"),
    ("sdf_rect_texture", "sdf(#ffffffff, 0 0 0 0, 0, #ff000000)"),
    ("sprite_texture", "sprite(ldlib2:textures/gui/icon.png)"),
    (
        "vanilla_sprite_texture",
        "vanilla-sprite(minecraft:toast/recipe_book)",
    ),
    ("shader_texture", "shader(ldlib2:fbm)"),
    (
        "group_texture",
        "group(border(1, #ffffffff), sprite(ldlib2:textures/gui/icon.png))",
    ),
];

/// `deserializeResource`.
pub type ReadResource = Rc<dyn Fn(&Value) -> Option<Value>>;
/// `UIElementProvider`, for a resource.
pub type PreviewMaker = Rc<dyn Fn(&Toolkit, &Value) -> UIElement>;
/// `onDragProvider`.
pub type PayloadMaker = Rc<dyn Fn(&ResourcePath, &Value) -> Value>;
/// Makes a resource of a file, given the namespace and the path the game finds it by.
pub type Importer = Rc<dyn Fn(&str, &str) -> Value>;
/// `onMenu`.
pub type MenuMaker = Rc<dyn Fn(&Toolkit, &Value, &mut MenuBuilder)>;

/// `Resource.DisplayMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DisplayMode {
    /// `LIST` — one below the other, with the name beside the picture.
    List,
    /// `GRID` — as many in a line as there is room for, with the name below.
    #[default]
    Grid,
}

/// Where a resource is edited.
#[derive(Clone)]
pub enum Editing {
    /// In a dialog over the panel, and written once that is confirmed. What a colour is.
    Dialog(Editor),
    /// `inspectorView.inspect` — in a row of the inspector, and written with every change.
    Inspector(Editor),
    /// In a view of its own, which can also show one that cannot be changed: `setCanOpen(path -> true)`.
    View,
}

/// An entry of `onCreateMenu`, or the one for `addDefault` — something to begin a new resource with.
#[derive(Clone)]
pub struct Preset {
    /// Beside its name in the menu.
    pub icon: Texture,
    /// What the menu calls it, a translation key.
    pub name: String,
    /// What the resource is called at first.
    pub file_name: String,
    /// Makes one.
    pub make: Rc<dyn Fn() -> Value>,
}

impl Preset {
    /// One that is always the same, and called `new_res`.
    pub fn new(name: &str, icon: Texture, value: Value) -> Self {
        Self {
            icon,
            name: name.to_owned(),
            file_name: NEW_NAME.to_owned(),
            make: Rc::new(move || value.clone()),
        }
    }
}

/// What a new resource is called when nothing says otherwise.
pub const NEW_NAME: &str = "new_res";

/// A kind of file that is not a resource, and that one can be made of. `canImportFile` and `importFile`.
#[derive(Clone)]
pub struct ImportRule {
    /// How its name ends, in lower case.
    pub suffix: &'static str,
    /// The folder of a namespace such files go in: `textures`.
    pub folder: &'static str,
    /// Makes the resource.
    pub make: Importer,
}

/// `Resource` — a kind of thing the editor keeps for later. See the module header.
#[derive(Clone)]
pub struct ResourceKind {
    /// `getName` — what it is called in files and, as a translation key, on its tab.
    pub name: String,
    /// `getIcon`.
    pub icon: Texture,
    /// `deserializeResource` — a value out of a file, or `None` when it is none of these.
    pub read: ReadResource,
    /// `setOnEdit`.
    pub editing: Editing,
    /// `getDefaultDisplayMode`.
    pub display: DisplayMode,
    /// `getDefaultUIWidth`.
    pub cell_width: i32,
    /// `buildBuiltin(BuiltinResourceProvider)` — what there is of it from the start.
    pub built_in: Vec<(String, Value)>,
    /// `addDefault` and `onCreateMenu`.
    pub presets: Vec<Preset>,
    /// `setUiSupplier` — what is in a cell.
    pub preview: PreviewMaker,
    /// `setOnDragProvider` — what is dropped where one of these is dragged. At first the resource.
    pub payload: PayloadMaker,
    /// `importFile`, besides its own files.
    pub imports: Vec<ImportRule>,
    /// `setOnMenu` — adds to the menu of one resource.
    pub menu: Option<MenuMaker>,
}

/// An element with nothing but a texture on it, as large as there is room.
pub fn picture(kit: &Toolkit, texture: Texture) -> UIElement {
    let picture = kit.element(Plain);
    picture.layout().width(FULL).height(FULL);
    picture.style().set_background(texture);
    picture
}

impl ResourceKind {
    /// `new Resource()` — one that shows its icon, and takes anything that is not null.
    pub fn new(name: &str, icon: Texture, editing: Editing) -> Self {
        let shown = icon.clone();
        Self {
            name: name.to_owned(),
            icon,
            read: Rc::new(|value| (!value.is_null()).then(|| value.clone())),
            editing,
            display: DisplayMode::default(),
            cell_width: 30,
            built_in: Vec::new(),
            presets: Vec::new(),
            preview: Rc::new(move |kit, _| picture(kit, shown.clone())),
            payload: Rc::new(|_, value| value.clone()),
            imports: Vec::new(),
            menu: None,
        }
    }

    /// `getFileExtension` — how the names of its files end: `.color.json`, for they are JSON. Whoever
    /// makes the [`PackAssets`](crate::utils::assets::PackAssets) tells it of this.
    pub fn suffix(&self) -> String {
        format!(".{}.json", self.name)
    }

    /// The name a file of this kind is shown by, or `None` when it is no such file.
    pub fn name_in<'a>(&self, file_name: &'a str) -> Option<&'a str> {
        let name = file_name.strip_suffix(&self.suffix())?;
        (!name.is_empty()).then_some(name)
    }

    /// `canImportFile`.
    pub fn can_import(&self, file: &Path) -> bool {
        let name = file.file_name().and_then(|name| name.to_str());
        let is_known = |name| self.name_in(name).is_some() || self.rule_for(name).is_some();
        name.is_some_and(is_known) && file.is_file()
    }

    /// How a file that is not a resource becomes one.
    pub fn rule_for(&self, file_name: &str) -> Option<&ImportRule> {
        let name = file_name.to_lowercase();
        self.imports.iter().find(|rule| name.ends_with(rule.suffix))
    }

    /// `readResourceFromFile` — what is in one of its files.
    ///
    /// # Errors
    ///
    /// When it cannot be read, or has something else in it.
    pub fn load(&self, file: &Path) -> io::Result<Value> {
        let saved: Value = FileUtility::load_json(file)?;
        let is_own = saved.get("type").and_then(Value::as_str) == Some(&self.name);
        let data = saved.get("data").filter(|_| is_own);
        let value = data.and_then(|data| (self.read)(data));
        value.ok_or_else(|| ErrorKind::InvalidData.into())
    }

    /// Writes one of its files, `{"type": …, "data": …}`, and makes the folders it is in.
    ///
    /// # Errors
    ///
    /// When it cannot be written, or `value` is none of these. A file that was there is kept then.
    pub fn save(&self, file: &Path, value: &Value) -> io::Result<()> {
        if (self.read)(value).is_none() {
            return Err(ErrorKind::InvalidData.into());
        }
        FileUtility::save_json(file, &json!({ "type": self.name, "data": value }))
    }

    /// `ColorsResource` — ARGB numbers.
    pub fn colors() -> Self {
        let editor = Editor::Color;
        let color = |value: &Value| value.as_i64().unwrap_or(-1) as i32;
        let accepted = editor.clone();
        Self {
            read: Rc::new(move |value| accepted.accept(value)),
            display: DisplayMode::List,
            cell_width: 15,
            built_in: COLORS
                .iter()
                .map(|(name, argb)| ((*name).to_owned(), json!(*argb as i32)))
                .collect(),
            presets: vec![Preset::new("color", icon("color"), json!(-1))],
            preview: Rc::new(move |kit, value| picture(kit, Texture::fill(color(value)))),
            menu: Some(Rc::new(move |kit, value, menu| {
                let number = color(value);
                menu.branch("ldlib.gui.editor.menu.copy_color", |menu| {
                    let hex = format!("{:06X}", number as u32);
                    for (shown, copied) in [
                        (format!("int({number})"), number.to_string()),
                        (format!("hex({hex})"), format!("#{hex}")),
                    ] {
                        let game = Rc::clone(&kit.game);
                        menu.leaf(shown.as_str(), move || game.set_clipboard(&copied));
                    }
                });
            })),
            ..Self::new("color", icon("color"), Editing::Dialog(editor))
        }
    }

    /// `TexturesResource` — the text a stylesheet has for a [`Texture`].
    pub fn textures() -> Self {
        let read = |value: &Value| Texture::parse(value.as_str()?);
        let shown = move |value: &Value| read(value).unwrap_or_default();
        Self {
            read: Rc::new(move |value| Some(json!(read(value)?.to_string()))),
            built_in: vec![
                ("empty".to_owned(), json!("empty")),
                (
                    "missing".to_owned(),
                    json!(format!("sprite({MISSING_IMAGE})")),
                ),
            ],
            presets: TEXTURES
                .iter()
                .map(|(name, lss)| {
                    let icon = Texture::parse(lss).unwrap_or_default();
                    let value = json!(icon.to_string());
                    Preset::new(name, icon, value)
                })
                .collect(),
            preview: Rc::new(move |kit, value| picture(kit, shown(value))),
            // By its name, so that whoever has it sees what becomes of it.
            payload: Rc::new(|path, _| json!(path.texture().to_string())),
            imports: vec![ImportRule {
                suffix: ".png",
                folder: "textures",
                make: Rc::new(|namespace, path| json!(format!("sprite({namespace}:{path})"))),
            }],
            ..Self::new(
                "texture",
                icon("picture"),
                Editing::Inspector(Editor::Texture),
            )
        }
    }

    /// `IRendererResource` — whatever the game saves of a renderer. Null is `IRenderer.EMPTY`.
    pub fn renderers() -> Self {
        Self {
            read: Rc::new(|value| (value.is_null() || value.is_object()).then(|| value.clone())),
            built_in: vec![("empty".to_owned(), Value::Null)],
            preview: Rc::new(renderer_preview),
            payload: Rc::new(|path, _| {
                json!({
                    "type": "ui_resource_renderer",
                    "data": { "resourcePath": path },
                })
            }),
            imports: vec![ImportRule {
                suffix: ".json",
                folder: "models",
                make: Rc::new(|namespace, path| {
                    // That is how the game calls it: `models/block/foo.json` is `block/foo`.
                    let model = path.strip_prefix("models/").unwrap_or(path);
                    let model = model.strip_suffix(".json").unwrap_or(model);
                    json!({
                        "type": "json_model",
                        "data": { "modelLocation": format!("{namespace}:{model}") },
                    })
                }),
            }],
            ..Self::new(
                "renderer",
                icon("model"),
                Editing::Inspector(Editor::Renderer),
            )
        }
    }

    /// `UIResource` — [`UITemplate`]s. It takes a [`Toolkit`] to make the elements of a new one.
    pub fn uis(kit: &Toolkit) -> Self {
        let read = |value: &Value| serde_json::from_value::<UITemplate>(value.clone()).ok();
        let (panel, hud) = (kit.clone(), kit.clone());
        let preset = |name: &str, file_name: &str, shown, make| Preset {
            icon: icon(shown),
            name: name.to_owned(),
            file_name: file_name.to_owned(),
            make,
        };
        Self {
            read: Rc::new(move |value| Some(json!(read(value)?))),
            presets: vec![
                preset(
                    "ui",
                    NEW_NAME,
                    "widget_basic",
                    Rc::new(move || json!(new_panel(&panel))),
                ),
                preset(
                    "ldlib.gui.editor.menu.add_hud",
                    "new_hud",
                    "screen",
                    Rc::new(move || json!(new_hud(&hud))),
                ),
            ],
            ..Self::new("ui", icon("widget_basic"), Editing::View)
        }
    }
}

/// `ClientWrapper.uiProvider` — the renderer on a block of its own, to be looked at and not touched.
fn renderer_preview(kit: &Toolkit, renderer: &Value) -> UIElement {
    let preview = kit.element(Scene::new(kit));
    preview.layout().width(FULL).height(FULL);
    if let Some(scene) = preview.widget::<Scene>() {
        scene.set_options(SceneOptions {
            is_interactive: false,
            is_draggable: false,
            is_scalable: false,
            marks_faces: false,
            marks_selected: false,
            has_tooltips: false,
        });
        scene.set_level(&Rc::new(RefCell::new(level_with(renderer))));
        scene.show((!renderer.is_null()).then_some(BlockPos::ZERO), true);
    }
    // Clicks are for the cell.
    preview.set_allow_hit_test(false);
    preview
}

/// The stylesheet new templates have, `StylesheetManager.GDP`.
fn new_stylesheets() -> Vec<String> {
    vec![format!("{}.lss", StylesheetManager::theme("gdp"))]
}

/// `setAddDefault` of `UIResourceProviderContainer`.
fn new_panel(kit: &Toolkit) -> UITemplate {
    let root = kit.element(Plain);
    root.layout().width(150.0).height(150.0);
    root.add_class("panel_bg");
    UITemplate::of(&root, new_stylesheets())
}

/// `createHud` — a root as large as the screen that shows nothing, with nine regions in it: one for each
/// corner, each edge and the middle.
pub fn new_hud(kit: &Toolkit) -> UITemplate {
    let root = kit.element(Plain);
    let layout = root.layout();
    layout
        .width(FULL)
        .height(FULL)
        .display(taffy::Display::Grid);
    // Thirds, whatever is in them. A long text on the left would push the middle ones off the middle of the
    // screen if they were `fr`.
    layout.lss("grid-template-columns", "repeat(3, 33.3333%)");
    layout.lss("grid-template-rows", "repeat(3, 33.3333%)");
    for (row, vertical) in ["top", "middle", "bottom"].into_iter().enumerate() {
        for (column, horizontal) in ["left", "center", "right"].into_iter().enumerate() {
            let region = kit.element(Plain);
            // By line and not by order, so that moving it in the hierarchy does not move it on the screen.
            region.layout().lss("grid-row", &(row + 1).to_string());
            region
                .layout()
                .lss("grid-column", &(column + 1).to_string());
            region.set_id(&format!("{vertical}_{horizontal}"));
            root.add_child(&region);
        }
    }
    UITemplate {
        hud: true,
        ..UITemplate::of(&root, new_stylesheets())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, TestGame, of};
    use crate::gui::ui::style::values::TextureShape;
    use crate::gui::ui::util::ITreeNode;

    #[test]
    fn everything_built_in_or_new_is_of_its_kind() {
        let bench = Bench::new();
        let kinds = [
            (ResourceKind::colors(), 40, 1),
            (ResourceKind::textures(), 2, 8),
            (ResourceKind::renderers(), 1, 0),
            (ResourceKind::uis(&bench.tools), 0, 2),
        ];
        for (kind, built_in, presets) in &kinds {
            assert_eq!(
                (kind.built_in.len(), kind.presets.len()),
                (*built_in, *presets)
            );
            let new = kind.presets.iter().map(|preset| (preset.make)());
            for value in kind
                .built_in
                .iter()
                .map(|(_, value)| value.clone())
                .chain(new)
            {
                assert_eq!((kind.read)(&value), Some(value.clone()), "{}", kind.name);
                let preview = (kind.preview)(&bench.tools, &value);
                assert!(preview.element_name().len() > 1);
            }
            assert_ne!(kind.icon, Texture::default(), "{}", kind.name);
            assert_eq!(kind.suffix(), format!(".{}.json", kind.name));
        }
        for preset in &kinds[1].0.presets {
            assert_ne!(preset.icon.shape, TextureShape::Empty, "{}", preset.name);
        }
    }

    #[test]
    fn what_is_something_else_is_refused() {
        let bench = Bench::new();
        for (kind, wrong) in [
            (ResourceKind::colors(), json!("red")),
            (ResourceKind::colors(), json!(0xffff_ffff_u32)),
            (ResourceKind::textures(), json!("sprite(")),
            (ResourceKind::textures(), json!(7)),
            (ResourceKind::renderers(), json!("stone")),
            (ResourceKind::uis(&bench.tools), json!({ "hud": true })),
            (
                ResourceKind::new("any", icon("file"), Editing::View),
                Value::Null,
            ),
        ] {
            assert_eq!((kind.read)(&wrong), None, "{} {wrong}", kind.name);
        }
    }

    #[test]
    fn a_new_hud_has_nine_regions_that_are_thirds() {
        let bench = Bench::new();
        let template = new_hud(&bench.tools);
        assert!(template.hud && !new_panel(&bench.tools).hud);
        let ui = template.create_ui(&bench.kit.elements, &bench.kit.sheets);
        let ui = bench.show(&ui.root);
        let right = ui.find("bottom_right").unwrap();
        assert!((right.position().x - 400.0 / 3.0).abs() < 1.0, "{right:?}");
        assert!((right.position().y - 200.0 / 3.0).abs() < 1.0);
        assert_eq!(ui.select("#top_left").len(), 1);
    }

    #[test]
    fn a_file_has_the_name_before_its_whole_suffix() {
        let kind = ResourceKind::colors();
        assert_eq!(kind.name_in("a.b.color.json"), Some("a.b"));
        assert_eq!(kind.name_in(".color.json"), None);
        assert_eq!(kind.name_in("a.json"), None);
        let textures = ResourceKind::textures();
        let make = &textures.rule_for("My Image.PNG").unwrap().make;
        assert_eq!(
            make("demo", "textures/a.png"),
            json!("sprite(demo:textures/a.png)")
        );
        assert!(
            !textures.can_import(Path::new("nowhere/a.png")),
            "it is not there"
        );
        let renderers = ResourceKind::renderers();
        let model = (renderers.rule_for("a.json").unwrap().make)("demo", "models/block/a.json");
        assert_eq!(model["data"]["modelLocation"], json!("demo:block/a"));
    }

    #[test]
    fn a_colour_is_copied_as_a_number_or_in_hex() {
        let game = TestGame::default();
        let bench = Bench::with(game.clone());
        let kind = ResourceKind::colors();
        let mut menu = MenuBuilder::default();
        (kind.menu.unwrap())(&bench.tools, &json!(-1), &mut menu);
        let menu = menu.build();
        for (entry, copied) in menu.children()[0]
            .children()
            .iter()
            .zip(["-1", "#FFFFFFFF"])
        {
            assert!(MenuBuilder::handle(entry));
            assert_eq!(*game.clipboard.borrow(), copied);
        }
        let preview = (kind.preview)(&bench.tools, &json!(-1));
        let _ui = bench.show(&preview);
        assert_eq!(preview.style().background(), Texture::fill(-1));
        let scene = renderer_preview(&bench.tools, &json!({ "type": "json_model" }));
        assert_eq!(of::<Scene>(&scene).blocks().len(), 1);
    }
}
