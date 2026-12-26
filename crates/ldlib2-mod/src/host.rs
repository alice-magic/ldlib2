//! `Minecraft.getInstance()`, as far as the library asks it anything: [`GameHost`] is its
//! [`ClientHost`](ldlib2::client::ClientHost).
//!
//! The game lends a hook its host for one call, and the library asks when it likes. So what the library may ask is
//! read beforehand, with [`GameHost::read`] once resources were loaded and [`GameHost::follow`] in every hook,
//! and the library is answered from that.
//!
//! What has the answer of a game that cannot do it, because nothing here needs more yet: the clipboard, sounds,
//! items, fluids, registries, folders and the editor's resources of [`Game`]; every image, sprite and resource
//! of [`GuiHost`]; and all of [`FontHost`], for the game draws the text.
//!
//! Translations are the exception, and they are read: [`GameHost::read`] takes `assets/<namespace>/lang/*.json`
//! out of the resource packs, which is where LDLib2's own words are.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::Vec2;
use ldlib2::client::ClientHost;
use ldlib2::client::font::source::FontHost;
use ldlib2::core::Platform;
use ldlib2::gui::texture::{AtlasSprite, SpriteScaling};
use ldlib2::gui::ui::elements::Game;
use ldlib2::gui::ui::rendering::{GuiHost, Surface};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::math::Size;
use ldlib2::utils::text::Localization;
use ldlib2::utils::xml::TextStyle;
use mod_api::{Identifier, PackType, Text};

/// `Font.lineHeight`.
const LINE_HEIGHT: f32 = 9.0;
/// The width of most letters, for one that was not measured.
const USUAL_WIDTH: f32 = 6.0;
/// Which characters are measured: those of ASCII and Latin-1 that can be seen, and the space.
// shortcut: anything else counts as `USUAL_WIDTH`, measure on demand once a UI shows another script.
const MEASURED: [std::ops::RangeInclusive<char>; 2] = [' '..='~', '\u{a0}'..='\u{ff}'];

/// An image the game can draw: the GUI atlas sprite it is packed under, and its size in its own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// What [`DrawContext::sprite`](mod_api::DrawContext::sprite) draws it by.
    pub name: String,
    /// How large it is, in its own pixels.
    pub size: [u32; 2],
}

/// The location an image is named by, as the GUI atlas names the file it is.
///
/// The library says `ldlib2:textures/gui/down.png`; the atlas, which strips `assets/` and `/textures/`
/// off a path when it packs one, says `ldlib2:gui/down`. Vanilla's are bare paths, and so is this for
/// anything that is not a texture under `textures/`.
fn atlas_name(location: &str) -> String {
    let Some((namespace, path)) = location.split_once(':') else {
        return location.to_owned();
    };
    let stem = path.strip_suffix(".png").unwrap_or(path);
    match stem.strip_prefix("textures/") {
        Some(relative) => format!("{namespace}:{relative}"),
        None => location.to_owned(),
    }
}

/// What was read from the game.
struct Known {
    /// When the game's clock was at zero.
    start: Instant,
    now: Cell<Instant>,
    gui_scale: Cell<f32>,
    framebuffer: Cell<Size>,
    widths: RefCell<HashMap<char, f32>>,
    stylesheets: RefCell<Vec<(String, String)>>,
    lang: RefCell<Rc<Localization>>,
    /// Where each image under `textures/gui` lies, by the location the library names it by. Filled by
    /// [`GameHost::read_sheets`] from the GUI atlas, which is why [`GuiHost`](ldlib2::gui::ui::rendering::GuiHost)
    /// can answer without a game to ask.
    sheets: RefCell<HashMap<String, Sheet>>,
    /// Whether [`GameHost::files`] has run.
    has_files: Cell<bool>,
}

/// The game, for the library. A clone is the same one.
#[derive(Clone)]
pub struct GameHost(Rc<Known>);

/// An instant to count from.
fn epoch() -> Instant {
    #[cfg(not(target_arch = "wasm32"))]
    return Instant::now();
    // SAFETY: in the `std` of wasm32-unknown-unknown an `Instant` is a `Duration`, which is two whole numbers for
    // which zero is a value. There is no safe way to one, for `Instant::now` panics there.
    #[cfg(target_arch = "wasm32")]
    return unsafe { std::mem::zeroed() };
}

impl Default for GameHost {
    /// One that knows nothing yet.
    fn default() -> Self {
        let start = epoch();
        Self(Rc::new(Known {
            start,
            now: Cell::new(start),
            gui_scale: Cell::new(1.0),
            framebuffer: Cell::default(),
            widths: RefCell::default(),
            stylesheets: RefCell::default(),
            lang: RefCell::default(),
            sheets: RefCell::default(),
            has_files: Cell::new(false),
        }))
    }
}

impl GameHost {
    /// `ResourceManager` — reads the stylesheets of all packs, and measures the font, which a pack can replace.
    /// Not in `client_resources_reloaded`: the game ends a mod that measures a text there.
    pub fn read(&self, game: &dyn mod_api::ClientHost) {
        let assets = PackType::ClientResources;
        let read = |id: Identifier| {
            let text = String::from_utf8(game.resource(assets, &id)?).ok()?;
            Some((id.to_string(), text))
        };
        let files = game.list_resources(assets, "lss", ".lss").into_iter();
        self.0.stylesheets.replace(files.filter_map(read).collect());
        let measure = |letter: char| {
            let width = game.text_width(&Text::literal(letter)).ok()?;
            Some((letter, width as f32))
        };
        let widths = MEASURED.into_iter().flatten().filter_map(measure);
        self.0.widths.replace(widths.collect());
        self.0.lang.replace(read_lang(game));
    }

    /// What can be another in every frame: the time and the window. Returns the time.
    pub fn follow(&self, game: &dyn mod_api::ClientHost) -> Instant {
        self.0
            .now
            .set(self.0.start + Duration::from_millis(game.millis()));
        if let Some(scale) = game.gui_scale() {
            self.0.gui_scale.set(scale as f32);
        }
        if let Some([width, height]) = game.window_size() {
            self.0
                .framebuffer
                .set(Size::of(width as i32, height as i32));
        }
        self.0.now.get()
    }

    /// Gives [`FileUtility`](ldlib2::utils::files::FileUtility) the game's files, once.
    ///
    /// `config_files` is `WorldOnly`, so `client_setup` is refused it and this waits for the first tick —
    /// see [`Seam::tick`](crate::seam::Seam::tick). Until then the library reads and writes `std::fs`, which
    /// on a wasm answers nothing.
    pub fn files(&self, game: &dyn mod_api::ClientHost) {
        if self.0.has_files.replace(true) {
            return;
        }
        crate::files::install(game);
    }

    /// Reads where every image under `textures/gui` lies, from the GUI atlas.
    ///
    /// The library asks [`GuiHost::image_size`](ldlib2::gui::ui::rendering::GuiHost::image_size) with no
    /// game to ask, and a `dyn ClientHost` cannot be kept — every host-area trait in the SDK lends one
    /// for a call and none hands back a handle. So the atlas is read here, once per load, and the
    /// answers are kept. A resource pack moves every region with it, so
    /// [`Seam::tick`](crate::seam::Seam::tick) reads again after each reload — which
    /// [`Hooks::texture_atlas_stitched`](mod_api::Hooks::texture_atlas_stitched) precedes.
    pub fn read_sheets(&self, game: &dyn mod_api::ClientHost) {
        let assets = PackType::ClientResources;
        let resolve = |id: Identifier| {
            // The library names an image by its resource path, which is what `list_resources` answers;
            // the atlas packs it under [`atlas_name`], and `gui_sprite` is asked by that.
            let location = match id.namespace() {
                "minecraft" => id.path().to_owned(),
                namespace => format!("{namespace}:{}", id.path()),
            };
            let name = atlas_name(&location);
            let region = game.gui_sprite(&Identifier::parse(&name).ok()?)?;
            Some((
                location,
                Sheet {
                    name,
                    size: region.size,
                },
            ))
        };
        let sheets = game
            .list_resources(assets, "textures/gui", ".png")
            .into_iter()
            .filter_map(resolve)
            .collect();
        self.0.sheets.replace(sheets);
    }

    /// Where an image lies in the GUI atlas, by the location the library names it by.
    pub fn sheet(&self, location: &str) -> Option<Sheet> {
        self.0.sheets.borrow().get(location).cloned()
    }

    /// The sheet of a [`vanilla-sprite`](ldlib2::gui::ui::style::values::TextureShape::VanillaSprite)
    /// location. That is `namespace:path`, and the image is `textures/gui/sprites/path.png` — see
    /// [`AssetImages::atlas_sprite`](ldlib2::gui::texture::AssetImages::atlas_sprite), which Java's does.
    fn sprite_sheet(&self, location: &str) -> Option<Sheet> {
        if let Some(sheet) = self.sheet(location) {
            return Some(sheet);
        }
        let (namespace, path) = location.split_once(':')?;
        self.sheet(&format!("{namespace}:textures/gui/sprites/{path}.png"))
    }

    /// A game with one stylesheet, and a window of 640 by 480 pixels at two to a unit.
    #[cfg(test)]
    pub fn fixture(location: &str, text: &str) -> Self {
        let host = Self::default();
        let sheet = (location.to_owned(), text.to_owned());
        host.0.stylesheets.replace(vec![sheet]);
        host.0.framebuffer.set(Size::of(640, 480));
        host.0.gui_scale.set(2.0);
        host
    }

    /// Puts an image in the sheet cache, for a test with no game to read the atlas.
    #[cfg(test)]
    pub fn with_sheet(self, location: &str, name: &str, size: [u32; 2]) -> Self {
        let sheet = Sheet {
            name: name.to_owned(),
            size,
        };
        self.0.sheets.borrow_mut().insert(location.to_owned(), sheet);
        self
    }

    /// `Minecraft.getMainRenderTarget`.
    pub fn window(&self) -> Surface {
        Surface::new("window", self.0.framebuffer.get(), self.0.gui_scale.get())
    }

    fn width(&self, text: &str) -> f32 {
        let widths = self.0.widths.borrow();
        let width = |letter| widths.get(&letter).copied().unwrap_or(USUAL_WIDTH);
        text.chars().map(width).sum()
    }
}

/// The words of the library, from `assets/<namespace>/lang/*.json` of the resource packs.
///
/// One language, not all of them: appending every file would let whichever came last replace the keys of the
/// others, and the SDK says nothing about which language the game is in — it offers
/// [`language_right_to_left`](mod_api::ClientHost::language_right_to_left) and no locale. So this takes
/// `en_us` where a pack has it, and the first file there is otherwise. LDLib2 ships four languages and only
/// the English one is in this mod's assets; the rest arrive with whoever puts them there.
fn read_lang(game: &dyn mod_api::ClientHost) -> Rc<Localization> {
    let assets = PackType::ClientResources;
    let read = |id: Identifier| {
        let text = String::from_utf8(game.resource(assets, &id)?).ok()?;
        serde_json::from_str::<BTreeMap<String, String>>(&text).ok()
    };
    let files = game.list_resources(assets, "lang", ".json");
    let mut lang = Localization::default();
    if let Some(entries) = prefer(&files).and_then(read) {
        lang.append(entries);
    }
    Rc::new(lang)
}

/// Which of the language files is the one: `en_us` where a pack has it, and the first there is otherwise.
fn prefer(files: &[Identifier]) -> Option<Identifier> {
    files
        .iter()
        .find(|id| id.to_string().ends_with("en_us.json"))
        .or_else(|| files.first())
        .cloned()
}

impl Platform for GameHost {}

impl FontHost for GameHost {}

impl Game for GameHost {
    fn text_width(&self, text: &str, _: &TextStyle) -> f32 {
        self.width(text)
    }

    fn gui_scale(&self) -> f32 {
        self.0.gui_scale.get()
    }

    /// `I18n`, over the language files that were read. See [`read_lang`].
    fn localization(&self) -> Rc<Localization> {
        Rc::clone(&self.0.lang.borrow())
    }
}

impl GuiHost for GameHost {
    /// `ITextureSize` — from the sheet [`GameHost::read_sheets`] read out of the GUI atlas.
    fn image_size(&self, location: &str) -> Option<Size> {
        let sheet = self.sheet(location)?;
        Some(Size::of(sheet.size[0] as i32, sheet.size[1] as i32))
    }

    /// `Minecraft.getGuiSprites().getSprite(location)`. A GUI sprite is stretched to fit: its scaling
    /// comes from a `.mcmeta`, and no theme here ships one.
    fn atlas_sprite(&self, location: &str) -> Option<AtlasSprite> {
        let sheet = self.sprite_sheet(location)?;
        Some(AtlasSprite {
            image: sheet.name,
            uv: [Vec2::ZERO, Vec2::ONE],
            scaling: SpriteScaling::Stretch,
        })
    }

    fn resource(&self, _: &str, _: &str) -> Option<Texture> {
        None
    }

    fn line_height(&self) -> f32 {
        LINE_HEIGHT
    }

    fn text_width(&self, text: &str) -> f32 {
        self.width(text)
    }

    /// The game has no bold here: see [`draw`](crate::draw).
    fn styled_width(&self, text: &str, _: &TextStyle) -> f32 {
        self.width(text)
    }

    fn split_lines(&self, text: &str, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut words = paragraph.split(' ');
            let mut line = words.next().unwrap_or_default().to_owned();
            for word in words {
                let longer = format!("{line} {word}");
                if self.width(&longer) <= width {
                    line = longer;
                } else {
                    lines.push(std::mem::replace(&mut line, word.to_owned()));
                }
            }
            lines.push(line);
        }
        lines
    }
}

impl ClientHost for GameHost {
    fn stylesheet_files(&self) -> Vec<(String, String)> {
        self.0.stylesheets.borrow().clone()
    }

    fn now(&self) -> Instant {
        self.0.now.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_wins_when_a_pack_has_it() {
        let of = |path: &str| Identifier::parse(path).unwrap();
        let files = [
            of("ldlib2:lang/zh_cn.json"),
            of("ldlib2:lang/en_us.json"),
            of("minecraft:lang/pt_br.json"),
        ];
        assert_eq!(prefer(&files).unwrap().to_string(), "ldlib2:lang/en_us.json");
        // With no English there, the first is what there is — not a better guess than that.
        let without_english = [files[0].clone(), files[2].clone()];
        assert_eq!(prefer(&without_english).unwrap().to_string(), "ldlib2:lang/zh_cn.json");
        assert!(prefer(&[]).is_none());
    }

    #[test]
    fn a_text_is_split_between_words() {
        let host = GameHost::default();
        // Each letter counts as six units.
        let split = |text| host.split_lines(text, 30.0);
        assert_eq!(split("ab cd ef"), ["ab cd", "ef"]);
        assert_eq!(split("a\n\nmuch longer"), ["a", "", "much", "longer"]);
        assert_eq!(split("  ab"), ["  ab"]);
        assert_eq!(split(""), [""; 0]);
    }
}
