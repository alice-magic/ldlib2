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

use ldlib2::client::ClientHost;
use ldlib2::client::font::source::FontHost;
use ldlib2::core::Platform;
use ldlib2::gui::texture::AtlasSprite;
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

    /// `Minecraft.getMainRenderTarget`.
    pub fn window(&self) -> Surface {
        Surface::new("window", self.0.framebuffer.get(), self.0.gui_scale.get())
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
    fn image_size(&self, _: &str) -> Option<Size> {
        None
    }

    fn atlas_sprite(&self, _: &str) -> Option<AtlasSprite> {
        None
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
