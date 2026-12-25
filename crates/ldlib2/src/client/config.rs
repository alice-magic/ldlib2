//! `LDLibClientConfig` — how text is drawn, as the player has set it.
//!
//! In Java it is a `ModConfigSpec` of NeoForge's: a file, a check of what is in it, a screen to set it on, and
//! an event when it changed. All four are here already, for the editor has settings too. So [`ClientConfig`]
//! is a page of [`Settings`], and [`EditorSettings`] of one page is the file:
//!
//! ```text
//! let settings = EditorSettings::new("config/ldlib2-client.json");
//! settings.register(client.config.clone());
//! settings.load_from_file()?;          // and settings.panel(&kit) is the screen
//! ```
//!
//! The event is nobody's. [`Client::tick`](super::Client::tick) looks whether the fonts were made for what is
//! set now, and makes them anew if not. That is between two frames, where Java has to take care to be.
//!
//! What is out of range is brought into it, and what makes no sense is as if it were not there, for each
//! entry by itself. `ModConfigSpec` does the same. A file without any of them is the defaults.
//!
//! # What was dropped
//!
//! - `uiBatching`. There is no other way to draw: see [`batch`](crate::gui::ui::rendering::batch).
//! - `isSmoothFont` asks whether the mod Modern UI is there, whose text is better. The host does, and sets
//!   [`FontRenderMode::Vanilla`].
//! - The answers for when the file was not read yet, which are the defaults.
//!
//! [`EditorSettings`]: crate::editor::settings::EditorSettings

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, from_value, json};

use crate::configurator::core::{
    ConfigNumber, Configurator, ConfiguratorGroup, Editor, IConfigurable, NumberEditor, NumberType,
};
use crate::configurator::ui::pick::Choices;
use crate::editor::settings::Settings;
use crate::editor::settings::pages::{field, whole};
use crate::utils::data::CompoundTag;

/// `LANG` — before every translation key.
const LANG: &str = "ldlib2.configuration.font";

/// `FontRenderMode` — how an outline becomes pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FontRenderMode {
    /// `VANILLA` — the game draws its text itself.
    Vanilla,
    /// `SDF` — always from the [field](super::font::field): any size, turned and zoomed, but a little soft.
    Sdf,
    /// `RASTER` — always from glyphs made at the size they are drawn at.
    Raster,
    /// `AUTO` — those for text that stands still on whole pixels, and the field for all other.
    #[default]
    Auto,
}

impl FontRenderMode {
    /// `values()`.
    pub const ALL: [Self; 4] = [Self::Vanilla, Self::Sdf, Self::Raster, Self::Auto];

    /// `toString` — `AUTO`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Vanilla => "VANILLA",
            Self::Sdf => "SDF",
            Self::Raster => "RASTER",
            Self::Auto => "AUTO",
        }
    }

    /// `getTranslatedName`, a translation key.
    pub fn key(name: &str) -> String {
        format!("{LANG}.fontRenderMode.{}", name.to_lowercase())
    }

    /// The one after it, which `/ldlib2_font mode` goes to.
    pub fn next(self) -> Self {
        let place = Self::ALL.iter().position(|mode| *mode == self);
        Self::ALL[(place.unwrap_or(0) + 1) % Self::ALL.len()]
    }
}

/// The `font` section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontConfig {
    /// `fontRenderMode`.
    pub font_render_mode: FontRenderMode,
    /// `fontAtlasSize` — the side of a page of glyphs, in pixels.
    pub font_atlas_size: usize,
    /// `sdfEmSize` — how large a letter is in the field. More keeps the corners of large text sharp.
    pub sdf_em_size: u32,
    /// `sdfSharpness` — more than one makes the edges of the field harder.
    pub sdf_sharpness: f32,
    /// `sdfWeight` — how much bolder text from the field is, in pixels.
    pub sdf_weight: f32,
    /// `fontRasterMaxSize` — the highest line glyphs are made for, in pixels.
    pub font_raster_max_size: u32,
    /// `fontRasterEvictSeconds` — how long the glyphs of a size are kept without being drawn.
    pub font_raster_evict_seconds: u64,
    /// `textLayoutCache` — whether where the letters of a text go is remembered.
    pub text_layout_cache: bool,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            font_render_mode: FontRenderMode::Auto,
            font_atlas_size: 1024,
            sdf_em_size: 48,
            sdf_sharpness: 1.0,
            sdf_weight: 0.0,
            font_raster_max_size: 256,
            font_raster_evict_seconds: 30,
            text_layout_cache: true,
        }
    }
}

/// `defineInRange` — the numbers, and what each can be.
const RANGES: [(&str, NumberType, f64, f64); 6] = [
    ("fontAtlasSize", NumberType::Integer, 256.0, 4096.0),
    ("sdfEmSize", NumberType::Integer, 16.0, 128.0),
    ("sdfSharpness", NumberType::Float, 0.1, 4.0),
    ("sdfWeight", NumberType::Float, -0.5, 0.5),
    ("fontRasterMaxSize", NumberType::Integer, 16.0, 512.0),
    ("fontRasterEvictSeconds", NumberType::Integer, 1.0, 600.0),
];

impl FontConfig {
    /// `ModConfigSpec.correct` — what `saved` says, as far as it makes sense.
    fn corrected(saved: &CompoundTag) -> Self {
        let Value::Object(mut fields) = json!(Self::default()) else {
            return Self::default();
        };
        for (key, value) in &mut fields {
            let Some(saved) = saved.get(key) else {
                continue;
            };
            let range = RANGES.iter().find(|(name, ..)| name == key);
            let read = match range {
                Some((_, kind, min, max)) => saved
                    .as_f64()
                    .and_then(|number| kind.cast(&json!(number.clamp(*min, *max)))),
                None if value.is_boolean() => Some(saved.clone()).filter(Value::is_boolean),
                None => {
                    let is_mode = FontRenderMode::ALL.iter().any(|mode| saved == mode.name());
                    is_mode.then(|| saved.clone())
                }
            };
            *value = read.unwrap_or(value.take());
        }
        from_value(Value::Object(fields)).unwrap_or_default()
    }

    /// `rasterEvictSeconds`.
    pub fn evict_after(&self) -> Duration {
        Duration::from_secs(self.font_raster_evict_seconds)
    }
}

/// `LDLibClientConfig`.
#[derive(Default)]
pub struct ClientConfig(Rc<RefCell<FontConfig>>);

impl ClientConfig {
    /// What [`Settings::id`] says.
    pub const ID: &str = "ldlib2:client";

    /// As it is now.
    pub fn font(&self) -> FontConfig {
        self.0.borrow().clone()
    }

    /// The setters. What is out of range is brought into it.
    pub fn set_font(&self, font: &FontConfig) {
        let saved = json!(font);
        self.0.replace(
            saved
                .as_object()
                .map(FontConfig::corrected)
                .unwrap_or_default(),
        );
    }
}

impl IConfigurable for ClientConfig {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let whole = whole(&self.0);
        let modes = FontRenderMode::ALL.map(|mode| json!(mode.name()));
        let modes = Choices::new(modes, |mode| {
            FontRenderMode::key(mode.as_str().unwrap_or_default())
        });
        let mut add = |key: &'static str, editor| {
            let name = format!("{LANG}.{key}");
            father.add(Configurator {
                tips: vec![format!("{name}.tooltip")],
                ..field(&whole, key, &name, editor)
            });
        };
        add("fontRenderMode", Editor::Custom(Rc::new(modes)));
        for (key, kind, min, max) in RANGES {
            let range = ConfigNumber::range(min, max);
            add(key, Editor::Number(NumberEditor::new(kind, Some(&range))));
        }
        add("textLayoutCache", Editor::Toggle);
    }
}

impl Settings for ClientConfig {
    fn id(&self) -> &str {
        Self::ID
    }

    fn path(&self) -> &str {
        "Text"
    }

    fn save(&self) -> Value {
        json!({ "font": self.font() })
    }

    fn load(&self, saved: &Value) -> bool {
        let Some(sections) = saved.as_object() else {
            return false;
        };
        let font = sections.get("font").and_then(Value::as_object);
        self.0
            .replace(font.map(FontConfig::corrected).unwrap_or_default());
        true
    }

    /// Nothing: [`Client::tick`](super::Client::tick) sees it.
    fn apply(&self) {}
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::editor::settings::EditorSettings;
    use crate::utils::scope::Scope;

    #[test]
    fn a_file_without_any_entries_is_the_defaults() {
        let config = ClientConfig::default();
        let set = FontConfig {
            sdf_em_size: 64,
            ..FontConfig::default()
        };
        for nothing in [json!({}), json!({ "font": {} }), json!({ "font": 3 })] {
            config.set_font(&set);
            assert_eq!(config.font(), set);
            assert!(config.load(&nothing), "{nothing}");
            assert_eq!(config.font(), FontConfig::default(), "{nothing}");
        }
        config.set_font(&set);
        for wrong in [json!(null), json!([]), json!("font")] {
            assert!(!config.load(&wrong));
            assert_eq!(config.font(), set);
        }
    }

    #[test]
    fn each_entry_is_read_by_itself_and_brought_into_its_range() {
        let config = ClientConfig::default();
        assert!(config.load(&json!({ "font": {
            "fontRenderMode": "RASTER",
            "fontAtlasSize": 1e9,
            "sdfEmSize": "large",
            "sdfSharpness": 0,
            "sdfWeight": 0.25,
            "fontRasterMaxSize": 100.9,
            "fontRasterEvictSeconds": null,
            "textLayoutCache": 0,
            "somethingElse": true,
        } })));
        let wanted = FontConfig {
            font_render_mode: FontRenderMode::Raster,
            font_atlas_size: 4096,
            sdf_sharpness: 0.1,
            sdf_weight: 0.25,
            font_raster_max_size: 100,
            ..FontConfig::default()
        };
        assert_eq!(config.font(), wanted);
        assert!(config.load(&json!({ "font": { "fontRenderMode": "COMIC" } })));
        assert_eq!(config.font(), FontConfig::default());
    }

    #[test]
    fn it_has_a_row_for_every_entry_and_a_file() {
        let config = Rc::new(ClientConfig::default());
        let mut group = ConfiguratorGroup::default();
        config.build_configurator(&mut group);
        let Value::Object(fields) = json!(config.font()) else {
            panic!("it is an object");
        };
        assert_eq!(group.configurators.len(), fields.len());
        for key in fields.keys() {
            let row = group.find(key).expect(key);
            assert_eq!(row.name, format!("{LANG}.{key}"));
            assert_eq!(row.tips, [format!("{LANG}.{key}.tooltip")]);
        }
        let edit = |key: &str, value: Value| {
            let row = group.find(key).and_then(Configurator::as_value).unwrap();
            row.edit(value).is_some()
        };
        assert!(edit("sdfEmSize", json!(96)));
        assert!(edit("fontRenderMode", json!("SDF")));
        assert!(!edit("fontRenderMode", json!("COMIC")));
        let font = config.font();
        assert_eq!(
            (font.sdf_em_size, font.font_render_mode.name()),
            (96, "SDF")
        );

        let folder = std::env::temp_dir().join(format!("ldlib2-client-{}", Uuid::new_v4()));
        let remove = folder.clone();
        let _scope = Scope::new(move || {
            let _ = std::fs::remove_dir_all(remove);
        });
        let file = |config: &Rc<ClientConfig>| {
            let settings = EditorSettings::new(folder.join("client.json"));
            settings.register(Rc::clone(config) as _);
            settings
        };
        file(&config).save_to_file().unwrap();
        let other = Rc::new(ClientConfig::default());
        assert_eq!(file(&other).load_from_file().unwrap(), [""; 0]);
        assert_eq!(other.font(), font);
    }

    #[test]
    fn the_modes_go_round() {
        let mut mode = FontRenderMode::Auto;
        let names = FontRenderMode::ALL.map(|_| {
            mode = mode.next();
            mode.name()
        });
        assert_eq!(names, ["VANILLA", "SDF", "RASTER", "AUTO"]);
        let key = FontRenderMode::key(mode.name());
        assert_eq!(key, "ldlib2.configuration.font.fontRenderMode.auto");
    }
}
