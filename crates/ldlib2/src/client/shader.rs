//! `client.shader` — the shaders that are files: what they say about themselves, their source, and the values
//! somebody set for them.
//!
//! # A shader without a device
//!
//! Is three things, and compiling is not one of them:
//!
//! - **What its `.json` declares**, a [`ShaderDefinition`]: which files it is made of, its images and its uniforms.
//! - **Its source**, [`ShaderSource`]: those files with their imports in place and the `#define`s added, ready for
//!   a compiler.
//! - **The values of its uniforms**, a [`ShaderHolder`]. An inspector edits them and a file keeps them.
//!
//! A [`Material::Shader`] names a shader, for a texture that carried one would be large and soon wrong. Whoever
//! draws it looks the name up in a [`ShaderLibrary`], which has all three. What the renderer's own materials are
//! drawn with is [`shader_of`].
//!
//! # What each class became
//!
//! | Java | Rust |
//! |---|---|
//! | `LDShaderHolder` | [`ShaderHolder`] |
//! | `LDShaderInstance`, `ILDShaderInstance` | [`ShaderDefinition`], [`ShaderSource`] |
//! | `LDProgramDefineManager` | an argument of [`ShaderDefinition::load`]. It is a global there so that a mixin into the compiler can read it |
//! | `LDLibShaders`, `LDLibRenderTypes` | [`shader_of`] and [`Material`] |
//!
//! # What was dropped
//!
//! - `management` and `uniform`: `Shader`, `ShaderProgram`, `ShaderManager`, `ShaderUBO`, `ShaderSSBO`,
//!   `UniformCache` and `UniformEntry` are GL calls with names, and nothing in the library but the reload command
//!   uses them. The files `LDLibShaders.init` loads for them, `round_box` and its likes, are not used either.
//! - `HDRTarget`, `MsaaTarget` and `LDPostChain`: kinds of targets, for another mod.
//! - `ShaderUtils.fastBlit`, and `RenderUtils.useStencil`, which is
//!   [`LayerClip::Mask`](crate::gui::ui::rendering::LayerClip::Mask).
//! - `SHADER_UID_DEFINE`, a `#define` that makes the source of each holder another, for the game keeps
//!   compiled programs by name.
//! - A sampler that is a render target. An offscreen surface has a name, like any image.
//!
//! # Deviations
//!
//! - A value of the wrong kind or length is refused. In Java some are, some are logged, and some are written past
//!   what the shader reads.
//! - A shader whose source is not there is an error that says which file. In Java it is `null` or a throw, by where
//!   it was noticed, and after some of them the defines are left on for the next shader.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::fmt;
use std::fs;
use std::rc::Rc;

use glam::Vec4;
use serde_json::{Value, from_value, json};

use crate::configurator::accessors::{IConfiguratorAccessor, ValueAccessor, builtins};
use crate::configurator::core::{
    Binding, Configurable, Configurator, ConfiguratorGroup, Editor, IConfigurable,
};
use crate::gui::ui::rendering::batch::Material;
use crate::gui::ui::style::values::identifier;
use crate::math::HDRColor;
use crate::syncdata::accessor::TypeDesc;
use crate::utils::ColorUtils;
use crate::utils::assets::AssetFiles;
use crate::utils::data::CompoundTag;

/// `HDR_UNIFORM_VERSION`.
const HDR_VERSION: i32 = 1;

/// `LDLibShaders` — the shader a material is drawn with, by the name of its `.json`.
pub fn shader_of(material: &Material) -> &str {
    match material {
        Material::Fill => "minecraft:rendertype_gui_overlay",
        Material::Image(_) => "ldlib2:gui_texture",
        Material::Tiled(_) => "ldlib2:sprite_blit_batched",
        Material::Sdf => "ldlib2:sdf_rect_batched",
        Material::Glyphs { is_field: true, .. } => "ldlib2:sdf_text",
        Material::Glyphs {
            is_field: false, ..
        } => "ldlib2:raster_text",
        Material::Shader { location, .. } => location,
        Material::Layer { .. } => "ldlib2:visual_layer",
    }
}

// ---- what it says ----

/// `Uniform` — a value for a shader.
#[derive(Clone, Debug, PartialEq)]
pub enum UniformValue {
    /// `int` to `ivec4`.
    Ints(Vec<i32>),
    /// `float` to `vec4`, and the matrices.
    Floats(Vec<f32>),
}

impl UniformValue {
    /// How many numbers it is.
    pub fn count(&self) -> usize {
        match self {
            Self::Ints(all) => all.len(),
            Self::Floats(all) => all.len(),
        }
    }

    /// Whether one can stand for the other.
    fn is_like(&self, other: &Self) -> bool {
        let is_int = |value: &Self| matches!(value, Self::Ints(_));
        is_int(self) == is_int(other) && self.count() == other.count()
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Ints(all) => json!(all),
            Self::Floats(all) => json!(all),
        }
    }

    /// A value like this one, out of JSON.
    fn read(&self, saved: &Value) -> Option<Self> {
        let read = match self {
            Self::Ints(_) => Self::Ints(from_value(saved.clone()).ok()?),
            Self::Floats(_) => Self::Floats(from_value(saved.clone()).ok()?),
        };
        read.is_like(self).then_some(read)
    }

    /// `parseUniformNode`.
    fn declared(uniform: &Value) -> Option<Self> {
        let count = usize::try_from(uniform["count"].as_u64()?).ok()?;
        let is_whole = match uniform["type"].as_str()? {
            "int" => count <= 4,
            "float" => count <= 4,
            "matrix2x2" => count == 4,
            "matrix3x3" => count == 9,
            "matrix4x4" => count == 16,
            _ => false,
        };
        let values = uniform["values"].as_array()?;
        let is_filled = values.len() == count || values.len() == 1;
        if count == 0 || !is_whole || !is_filled {
            return None;
        }
        let values: Option<Vec<f64>> = values.iter().map(Value::as_f64).collect();
        // One for all of them.
        let mut values = values?;
        values.resize(count, values[0]);
        Some(if uniform["type"] == "int" {
            Self::Ints(values.into_iter().map(|value| value as i32).collect())
        } else {
            Self::Floats(values.into_iter().map(|value| value as f32).collect())
        })
    }
}

/// Which of its programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// `.vsh`.
    Vertex,
    /// `.fsh`.
    Fragment,
    /// `.gsh`, which only this library's shaders can have.
    Geometry,
}

impl Stage {
    fn extension(self) -> &'static str {
        match self {
            Self::Vertex => "vsh",
            Self::Fragment => "fsh",
            Self::Geometry => "gsh",
        }
    }
}

/// `shaders/core/….json`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderDefinition {
    /// `shaderLocation` — `ldlib2:fbm`.
    pub location: String,
    /// `vertex`, `fragment` and `geometry`: the names of its files.
    pub programs: BTreeMap<Stage, String>,
    /// `samplers`, by name.
    pub samplers: Vec<String>,
    /// `uniforms`, and what they are at first.
    pub uniforms: Vec<(String, UniformValue)>,
}

/// Why there is no shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderError {
    /// There is no `.json` of this name.
    Unknown(String),
    /// It is not what one should be.
    Malformed(String),
    /// The `.json` names a file that is not there, or one that it imports is not.
    NoSource(String),
}

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(location) => write!(f, "no shader {location}"),
            Self::Malformed(location) => write!(f, "the shader {location} cannot be read"),
            Self::NoSource(file) => write!(f, "no shader source {file}"),
        }
    }
}

impl Error for ShaderError {}

/// What a compiler takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderSource(pub BTreeMap<Stage, String>);

impl ShaderDefinition {
    /// `new ShaderInstance`, as far as it reads the `.json`.
    pub fn parse(location: &str, file: &Value) -> Option<Self> {
        let program = |name: &str| file[name].as_str().and_then(identifier);
        let mut programs = BTreeMap::new();
        programs.insert(Stage::Vertex, program("vertex")?);
        programs.insert(Stage::Fragment, program("fragment")?);
        if !file["geometry"].is_null() {
            programs.insert(Stage::Geometry, program("geometry")?);
        }
        let all = |name: &str| file[name].as_array().into_iter().flatten();
        let name = |entry: &Value| entry["name"].as_str().map(str::to_owned);
        let samplers: Option<Vec<_>> = all("samplers").map(name).collect();
        let uniforms =
            all("uniforms").map(|entry| Some((name(entry)?, UniformValue::declared(entry)?)));
        let uniforms: Option<Vec<_>> = uniforms.collect();
        Some(Self {
            location: location.to_owned(),
            programs,
            samplers: samplers?,
            uniforms: uniforms?,
        })
    }

    /// `LDShaderInstance.create`, up to the compiler. `read` gives what is in a file, by its namespace and its
    /// path.
    ///
    /// # Errors
    ///
    /// When any of its files is not there, or the first is not a shader's.
    pub fn load(location: &str, read: ReadFile<'_>) -> Result<Self, ShaderError> {
        let unknown = || ShaderError::Unknown(location.to_owned());
        let name = identifier(location).ok_or_else(unknown)?;
        let (namespace, path) = name.split_once(':').ok_or_else(unknown)?;
        let text = read(namespace, &format!("shaders/core/{path}.json")).ok_or_else(unknown)?;
        let file = serde_json::from_str(&text).ok();
        file.and_then(|file| Self::parse(&name, &file))
            .ok_or(ShaderError::Malformed(name))
    }

    /// The source of all its programs, with `defines` in each.
    ///
    /// # Errors
    ///
    /// When there is none for one of them, or something it imports is missing.
    pub fn source(
        &self,
        defines: &[&str],
        read: ReadFile<'_>,
    ) -> Result<ShaderSource, ShaderError> {
        let load = |(stage, name): (&Stage, &String)| {
            let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
            let path = format!("shaders/core/{path}.{}", stage.extension());
            let missing = || ShaderError::NoSource(format!("{namespace}:{path}"));
            let text = read(namespace, &path).ok_or_else(missing)?;
            if text.trim().is_empty() {
                return Err(missing());
            }
            let mut imports = Imports {
                read,
                known: HashSet::new(),
                version: 0,
            };
            let body = imports.expand(&text, namespace, &path)?;
            Ok((*stage, imports.finish(&body, defines)))
        };
        let programs: Result<_, _> = self.programs.iter().map(load).collect();
        programs.map(ShaderSource)
    }
}

/// `ResourceProvider` — what is in the file at this path of this namespace.
pub type ReadFile<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

/// `GlslPreprocessor`, and the mixin that adds the defines.
struct Imports<'a> {
    read: ReadFile<'a>,
    /// Each is only taken once, so none can be in itself.
    known: HashSet<String>,
    /// The highest `#version` there is in any file.
    version: u32,
}

impl Imports<'_> {
    /// The text with its imports in place, and without its version.
    fn expand(&mut self, text: &str, namespace: &str, path: &str) -> Result<String, ShaderError> {
        let mut lines = String::with_capacity(text.len());
        for line in text.lines() {
            if let Some(version) = version_in(line) {
                self.version = self.version.max(version);
                // So that what a compiler complains about is where it says.
                lines.push('\n');
                continue;
            }
            let Some((name, is_relative)) = import_in(line) else {
                lines.push_str(line);
                lines.push('\n');
                continue;
            };
            let (namespace, path) = if is_relative {
                let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                (namespace, format!("{folder}/{name}"))
            } else {
                let (namespace, name) = name.split_once(':').unwrap_or(("minecraft", name));
                (namespace, format!("shaders/include/{name}"))
            };
            let file = format!("{namespace}:{path}");
            if self.known.insert(file.clone()) {
                let text = (self.read)(namespace, &path).ok_or(ShaderError::NoSource(file))?;
                lines.push_str(&self.expand(&text, namespace, &path)?);
            }
        }
        Ok(lines)
    }

    /// `ldlib2$appendDefines` — the version has to come first, and the defines before all else.
    fn finish(&self, body: &str, defines: &[&str]) -> String {
        let mut text = String::new();
        if self.version > 0 {
            text.push_str(&format!("#version {}\n", self.version));
        }
        for define in defines {
            text.push_str(&format!("#define {define}\n"));
        }
        text + body
    }
}

/// `REGEX_VERSION` — the number of a `#version 150`.
fn version_in(line: &str) -> Option<u32> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("version")?.trim_start();
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// `REGEX_MOJ_IMPORT` — what a `#moj_import <fog.glsl>` names, and whether it is one in quotes, beside this
/// file.
fn import_in(line: &str) -> Option<(&str, bool)> {
    let rest = line.trim().strip_prefix("#moj_import")?.trim();
    let quoted = rest.strip_prefix('"').and_then(|rest| rest.split_once('"'));
    let named = rest.strip_prefix('<').and_then(|rest| rest.split_once('>'));
    let quoted = quoted.map(|(name, _)| (name, true));
    quoted.or(named.map(|(name, _)| (name, false)))
}

// ---- what was set ----

/// `isBuiltinSampler` — one that whoever draws fills in.
fn is_own_sampler(name: &str) -> bool {
    !name.starts_with("Sampler")
}

/// `isBuiltinUniform`, the other way round: whether it is for a user to set. The rest the game fills in, and
/// [`Material::Shader`] those that begin with `U_`.
fn is_own_uniform(name: &str) -> bool {
    const GAME: [&str; 15] = [
        "ModelViewMat",
        "ProjMat",
        "TextureMat",
        "ScreenSize",
        "ColorModulator",
        "Light0_Direction",
        "Light1_Direction",
        "GlintAlpha",
        "FogStart",
        "FogEnd",
        "FogColor",
        "FogShape",
        "LineWidth",
        "GameTime",
        "ChunkOffset",
    ];
    !name.starts_with("U_") && !GAME.contains(&name)
}

/// `isHDRUniform` — whether a `vec4` of this name is a colour that can be brighter than white. A shader does not
/// say so otherwise.
fn is_hdr(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("hdr") || name.contains("emission")
}

type DynamicUniform = Rc<dyn Fn() -> UniformValue>;
type DynamicSampler = Rc<dyn Fn() -> String>;

struct HolderState {
    definition: ShaderDefinition,
    uniforms: BTreeMap<String, UniformValue>,
    /// `hdrUniformCache` — what a uniform has is the colour times its intensity, and which was which cannot be
    /// told from that.
    hdr: BTreeMap<String, HDRColor>,
    samplers: BTreeMap<String, String>,
    dynamic_uniforms: BTreeMap<String, DynamicUniform>,
    dynamic_samplers: BTreeMap<String, DynamicSampler>,
}

/// `LDShaderHolder` — a shader with values for its uniforms and images. A clone is the same one.
///
/// Java has another instance for each set of defines, and writes every value to all of them. The values are not
/// the program's here: whoever has compiled several draws all of them with these.
#[derive(Clone)]
pub struct ShaderHolder(Rc<RefCell<HolderState>>);

impl ShaderHolder {
    /// `create`, with the values the file has.
    pub fn new(definition: ShaderDefinition) -> Self {
        let own = definition.uniforms.iter();
        let own = own.filter(|(name, _)| is_own_uniform(name)).cloned();
        Self(Rc::new(RefCell::new(HolderState {
            uniforms: own.collect(),
            definition,
            hdr: BTreeMap::new(),
            samplers: BTreeMap::new(),
            dynamic_uniforms: BTreeMap::new(),
            dynamic_samplers: BTreeMap::new(),
        })))
    }

    /// What its file says.
    pub fn definition(&self) -> ShaderDefinition {
        self.0.borrow().definition.clone()
    }

    /// `getUniform`. `None` for one it does not have, or that the game fills in.
    pub fn uniform(&self, name: &str) -> Option<UniformValue> {
        self.0.borrow().uniforms.get(name).cloned()
    }

    /// `allUniforms(name).forEach(set)`. False when there is no such uniform, or it is another kind of value.
    pub fn set_uniform(&self, name: &str, value: UniformValue) -> bool {
        let mut state = self.0.borrow_mut();
        let known = state.uniforms.get_mut(name);
        let is_set = known.is_some_and(|known| {
            let is_like = known.is_like(&value);
            if is_like {
                *known = value;
            }
            is_like
        });
        if is_set {
            // It was set some other way, and what it was made of is gone.
            state.hdr.remove(name);
        }
        is_set
    }

    /// `getHDRUniform` — the colour that was set, or one worked out from what the uniform has.
    pub fn hdr_uniform(&self, name: &str) -> HDRColor {
        let mut state = self.0.borrow_mut();
        if let Some(known) = state.hdr.get(name) {
            return *known;
        }
        let color = match state.uniforms.get(name) {
            Some(UniformValue::Floats(all)) if all.len() == 4 => {
                HDRColor::from_premultiplied(all[0], all[1], all[2], all[3])
            }
            _ => return HDRColor::black(),
        };
        state.hdr.insert(name.to_owned(), color);
        color
    }

    /// `setHDRUniform`. The alpha a shader is given is one, so that one written for a colour times its alpha gets
    /// the same.
    pub fn set_hdr_uniform(&self, name: &str, color: &HDRColor) -> bool {
        let value = UniformValue::Floats(color.to_vec4_opaque().to_array().to_vec());
        let is_set = self.set_uniform(name, value);
        if is_set {
            let mut state = self.0.borrow_mut();
            state.hdr.insert(name.to_owned(), *color);
        }
        is_set
    }

    /// `samplerCache.get` — the image a sampler reads.
    pub fn sampler(&self, name: &str) -> Option<String> {
        self.0.borrow().samplers.get(name).cloned()
    }

    /// `setSamplerCache`. `None` is none. False when it has no such sampler, or the game fills it in.
    pub fn set_sampler(&self, name: &str, image: Option<String>) -> bool {
        let mut state = self.0.borrow_mut();
        let is_known = is_own_sampler(name) && state.definition.samplers.iter().any(|s| s == name);
        if is_known {
            match image {
                Some(image) => state.samplers.insert(name.to_owned(), image),
                None => state.samplers.remove(name),
            };
        }
        is_known
    }

    /// `addDynamicUniform` — asks for a value whenever it is drawn, in place of the one that was set.
    pub fn add_dynamic_uniform(&self, name: &str, value: impl Fn() -> UniformValue + 'static) {
        let mut state = self.0.borrow_mut();
        state
            .dynamic_uniforms
            .insert(name.to_owned(), Rc::new(value));
    }

    /// `addDynamicSampler`.
    pub fn add_dynamic_sampler(&self, name: &str, image: impl Fn() -> String + 'static) {
        let mut state = self.0.borrow_mut();
        state
            .dynamic_samplers
            .insert(name.to_owned(), Rc::new(image));
    }

    /// `removeDynamicUniform` and `removeDynamicSampler`.
    pub fn remove_dynamic(&self, name: &str) {
        let mut state = self.0.borrow_mut();
        state.dynamic_uniforms.remove(name);
        state.dynamic_samplers.remove(name);
    }

    /// `apply` — every uniform and every image to draw it with now. What the game fills in is not here, and a
    /// value that does not fit is what was set.
    pub fn values(&self) -> (BTreeMap<String, UniformValue>, BTreeMap<String, String>) {
        let (mut uniforms, mut samplers, dynamic) = {
            let state = self.0.borrow();
            let dynamic = (
                state.dynamic_uniforms.clone(),
                state.dynamic_samplers.clone(),
            );
            (state.uniforms.clone(), state.samplers.clone(), dynamic)
        };
        for (name, value) in dynamic.0 {
            if let Some(known) = uniforms.get_mut(&name) {
                let value = value();
                if known.is_like(&value) {
                    *known = value;
                }
            }
        }
        let images = dynamic.1.into_iter().map(|(name, image)| (name, image()));
        samplers.extend(images);
        (uniforms, samplers)
    }

    /// `serializeNBT`.
    pub fn save(&self) -> CompoundTag {
        let state = self.0.borrow();
        let uniforms = state.uniforms.iter();
        let uniforms: CompoundTag = uniforms
            .map(|(name, value)| (name.clone(), value.to_json()))
            .collect();
        let samplers = state.samplers.iter();
        let samplers: CompoundTag = samplers
            .map(|(name, image)| {
                (
                    name.clone(),
                    json!({ "type": "texture", "resource": image }),
                )
            })
            .collect();
        let saved = [
            ("uniforms", json!(uniforms)),
            ("hdrUniforms", json!(state.hdr)),
            ("hdrVersion", json!(HDR_VERSION)),
            ("samplers", json!(samplers)),
        ];
        let saved = saved.into_iter();
        saved.map(|(name, part)| (name.to_owned(), part)).collect()
    }

    /// `deserializeNBT`. What the shader does not have, or not like that, is left out. The dynamic ones go.
    pub fn load(&self, saved: &CompoundTag) {
        {
            let mut state = self.0.borrow_mut();
            state.hdr.clear();
            state.samplers.clear();
            state.dynamic_uniforms.clear();
            state.dynamic_samplers.clear();
        }
        let part = |name: &str| saved.get(name).and_then(Value::as_object);
        for (name, value) in part("uniforms").into_iter().flatten() {
            let read = self.uniform(name).and_then(|own| own.read(value));
            if let Some(read) = read {
                self.set_uniform(name, read);
            }
        }
        if let Some(colors) = part("hdrUniforms") {
            for (name, color) in colors {
                if let Ok(color) = from_value(color.clone()) {
                    self.set_hdr_uniform(name, &color);
                }
            }
        } else {
            // From before there were any: the fourth number was the intensity.
            let names = self.0.borrow().uniforms.keys().cloned().collect::<Vec<_>>();
            let is_saved =
                |name: &String| part("uniforms").is_some_and(|all| all.contains_key(name));
            for name in names.iter().filter(|name| is_hdr(name) && is_saved(name)) {
                if let Some(UniformValue::Floats(all)) = self.uniform(name)
                    && let [r, g, b, intensity] = all[..]
                {
                    self.set_hdr_uniform(name, &HDRColor::new(r, g, b, 1.0, intensity));
                }
            }
        }
        for (name, image) in part("samplers").into_iter().flatten() {
            let image = image["resource"]
                .as_str()
                .filter(|_| image["type"] == "texture");
            if let Some(image) = image.and_then(identifier) {
                self.set_sampler(name, Some(image));
            }
        }
    }

    /// The same holder for what its file says now. What was set stays, as far as the shader still has it, and what
    /// is asked for when it is drawn.
    fn redefine(&self, definition: ShaderDefinition) {
        let new = Self::new(definition);
        new.load(&self.save());
        let (mut own, mut new) = (self.0.borrow_mut(), new.0.borrow_mut());
        std::mem::swap(&mut *own, &mut *new);
        std::mem::swap(&mut own.dynamic_uniforms, &mut new.dynamic_uniforms);
        std::mem::swap(&mut own.dynamic_samplers, &mut new.dynamic_samplers);
    }

    // ---- the inspector ----

    /// The row of a uniform: a number, a vector or a colour, by how many numbers it is and what it is called.
    fn row(&self, name: &str, value: &UniformValue) -> Option<Configurator> {
        let lower = name.to_lowercase();
        let says = |words: [&str; 2]| words.iter().any(|word| lower.contains(word));
        let vector = match value {
            UniformValue::Ints(all) => ["Int", "IVec2", "IVec3", "IVec4"].get(all.len() - 1),
            UniformValue::Floats(all) => match all.len() {
                4 if is_hdr(name) => return Some(self.hdr_row(name)),
                4 if says(["color", "rgba"]) => return Some(self.color_row(name)),
                3 if says(["color", "rgb"]) => return Some(self.color_row(name)),
                count => ["Float", "Vec2", "Vec3", "Vec4"].get(count - 1),
            },
        };
        let kind = TypeDesc::Named(vector?);
        let known = builtins().into_iter().find(|(desc, _)| *desc == kind);
        let (read, write) = (self.clone(), self.clone());
        let (from, to) = (name.to_owned(), name.to_owned());
        let is_single = value.count() == 1;
        let binding = Binding::new(
            move || {
                let value = read.uniform(&from).map(|value| value.to_json());
                let value = value.unwrap_or_default();
                if is_single { value[0].clone() } else { value }
            },
            move |value| {
                let value = if is_single { json!([value]) } else { value };
                let read = write.uniform(&to).and_then(|own| own.read(&value));
                if let Some(read) = read {
                    write.set_uniform(&to, read);
                }
            },
        );
        Some(known?.1.create(name, binding, &live()))
    }

    /// `HDRColorConfigurator`.
    fn hdr_row(&self, name: &str) -> Configurator {
        let (read, write) = (self.clone(), self.clone());
        let (from, to) = (name.to_owned(), name.to_owned());
        let binding = Binding::new(
            move || json!(read.hdr_uniform(&from)),
            move |value| {
                if let Ok(color) = from_value(value) {
                    write.set_hdr_uniform(&to, &color);
                }
            },
        );
        let editor = Editor::HdrColor { alpha: false };
        let row = ValueAccessor::widget(json!(HDRColor::black()), editor);
        row.create(name, binding, &live())
    }

    /// `ColorConfigurator`, of three numbers or four.
    fn color_row(&self, name: &str) -> Configurator {
        let (read, write) = (self.clone(), self.clone());
        let (from, to) = (name.to_owned(), name.to_owned());
        let binding = Binding::new(
            move || match read.uniform(&from) {
                Some(UniformValue::Floats(all)) => {
                    let part = |at: usize| all.get(at).copied().unwrap_or(1.0);
                    json!(ColorUtils::from_vec4(Vec4::new(
                        part(0),
                        part(1),
                        part(2),
                        part(3)
                    )))
                }
                _ => Value::Null,
            },
            move |value| {
                let color = value.as_i64().map(|argb| ColorUtils::to_vec4(argb as i32));
                let count = write.uniform(&to).map_or(0, |own| own.count());
                if let Some(color) = color {
                    let parts = color.to_array()[..count.min(4)].to_vec();
                    write.set_uniform(&to, UniformValue::Floats(parts));
                }
            },
        );
        ValueAccessor::widget(json!(-1), Editor::Color).create(name, binding, &live())
    }
}

/// `forceUpdate` — a value may be set from elsewhere.
fn live() -> Configurable {
    Configurable {
        force_update: true,
        ..Configurable::default()
    }
}

impl IConfigurable for ShaderHolder {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let definition = self.definition();
        for name in definition
            .samplers
            .iter()
            .filter(|name| is_own_sampler(name))
        {
            let (read, write) = (self.clone(), self.clone());
            let (from, to) = (name.clone(), name.clone());
            let binding = Binding::new(
                move || json!(read.sampler(&from)),
                move |value| {
                    write.set_sampler(&to, value.as_str().and_then(identifier));
                },
            );
            let row = ValueAccessor::widget(Value::Null, Editor::Id(None));
            father.add(row.create(name, binding, &live()));
        }
        let own = definition.uniforms.iter();
        for (name, value) in own.filter(|(name, _)| is_own_uniform(name)) {
            if let Some(row) = self.row(name, value) {
                father.add(row);
            }
        }
    }
}

// ---- all of them ----

/// `LDLibShaders.CACHE` — the shaders that were asked for, by name, and those that are none.
#[derive(Default)]
pub struct ShaderLibrary(RefCell<BTreeMap<String, Result<ShaderHolder, ShaderError>>>);

impl ShaderLibrary {
    /// `createSafe` — the shader of that name, read when it is first asked for.
    ///
    /// # Errors
    ///
    /// The same whenever it is asked for, until [`Self::reload`].
    pub fn get(&self, location: &str, read: ReadFile<'_>) -> Result<ShaderHolder, ShaderError> {
        let known = self.0.borrow().get(location).cloned();
        known.unwrap_or_else(|| {
            let holder = ShaderDefinition::load(location, read).map(ShaderHolder::new);
            self.0
                .borrow_mut()
                .insert(location.to_owned(), holder.clone());
            holder
        })
    }

    /// `reload` — reads them all again. A holder somebody has is still the one for its shader, with what was set for
    /// it as far as the shader has that. One whose file is gone is forgotten here, and stays as it was.
    pub fn reload(&self, read: ReadFile<'_>) {
        for (location, old) in self.0.take() {
            let new = ShaderDefinition::load(&location, read).map(|definition| match old {
                Ok(holder) => {
                    holder.redefine(definition);
                    holder
                }
                Err(_) => ShaderHolder::new(definition),
            });
            self.0.borrow_mut().insert(location, new);
        }
    }
}

/// A [`ReadFile`] over the layers of [`AssetFiles`].
pub fn read_asset(files: &AssetFiles, namespace: &str, path: &str) -> Option<String> {
    fs::read_to_string(files.find(namespace, path)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHADER: &str = r#"{
        "vertex": "test:glow", "fragment": "test:glow",
        "samplers": [{ "name": "Sampler0" }, { "name": "Noise" }],
        "uniforms": [
            { "name": "ProjMat", "type": "matrix4x4", "count": 16, "values": [0] },
            { "name": "U_GuiRect", "type": "float", "count": 4, "values": [0, 0, 1, 1] },
            { "name": "Steps", "type": "int", "count": 1, "values": [4] },
            { "name": "Offset", "type": "float", "count": 2, "values": [0.5] },
            { "name": "TintColor", "type": "float", "count": 4, "values": [1, 0, 0, 1] },
            { "name": "RgbEdge", "type": "float", "count": 3, "values": [0, 0, 1] },
            { "name": "HdrGlow", "type": "float", "count": 4, "values": [2, 0, 0, 1] }
        ]
    }"#;

    /// The files of a namespace called `test`.
    fn read(namespace: &str, path: &str) -> Option<String> {
        let text = match (namespace, path) {
            ("test", "shaders/core/glow.json") => SHADER,
            ("test", "shaders/core/glow.vsh") => "\n#version 150\nvoid main() {}",
            ("test", "shaders/core/glow.fsh") => {
                "#version 150\n#moj_import <test:noise.glsl>\n#moj_import \"near.glsl\"\nout vec4 c;"
            }
            ("test", "shaders/include/noise.glsl") => {
                "#version 330\n#moj_import <test:noise.glsl>\nfloat noise();"
            }
            ("test", "shaders/core/near.glsl") => "#moj_import <test:noise.glsl>\nfloat near();",
            ("test", "shaders/core/hollow.json") => {
                r#"{ "vertex": "test:glow", "fragment": "test:hollow" }"#
            }
            ("test", "shaders/core/blank.json") => {
                r#"{ "vertex": "test:glow", "fragment": "test:blank" }"#
            }
            ("test", "shaders/core/blank.fsh") => " \n",
            ("test", "shaders/core/lost.json") => {
                r#"{ "vertex": "test:lost", "fragment": "test:glow" }"#
            }
            ("test", "shaders/core/lost.vsh") => "#moj_import <gone.glsl>",
            ("test", "shaders/core/broken.json") => "{",
            _ => return None,
        };
        Some(text.to_owned())
    }

    fn holder() -> ShaderHolder {
        ShaderHolder::new(ShaderDefinition::load("test:glow", &read).unwrap())
    }

    #[test]
    fn the_source_has_its_imports_once_and_its_defines_first() {
        let shader = ShaderDefinition::load("test:glow", &read).unwrap();
        assert_eq!(shader.samplers, ["Sampler0", "Noise"]);
        let source = shader.source(&["FAST", "STEPS 4"], &read).unwrap().0;
        assert_eq!(source.len(), 2);
        let lines = |stage| {
            let text: &String = &source[&stage];
            let lines = text.lines().filter(|line| !line.is_empty());
            lines.map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(
            lines(Stage::Fragment),
            [
                "#version 330",
                "#define FAST",
                "#define STEPS 4",
                "float noise();",
                "float near();",
                "out vec4 c;",
            ]
        );
        assert_eq!(lines(Stage::Vertex)[0], "#version 150");
        assert_eq!(version_in("  #  version 150 core"), Some(150));
        assert_eq!(version_in("// #version 150"), None);
    }

    #[test]
    fn a_shader_without_a_source_says_what_is_missing() {
        let load = |name: &str| ShaderDefinition::load(name, &read);
        let missing = |file: &str| Err(ShaderError::NoSource(file.to_owned()));
        assert_eq!(
            load("test:gone"),
            Err(ShaderError::Unknown("test:gone".into()))
        );
        assert_eq!(
            load("not a name"),
            Err(ShaderError::Unknown("not a name".into()))
        );
        assert_eq!(
            load("test:broken"),
            Err(ShaderError::Malformed("test:broken".into()))
        );
        for (name, file) in [
            ("test:hollow", "test:shaders/core/hollow.fsh"),
            ("test:blank", "test:shaders/core/blank.fsh"),
            ("test:lost", "minecraft:shaders/include/gone.glsl"),
        ] {
            assert_eq!(load(name).unwrap().source(&[], &read), missing(file));
        }
        for wrong in [
            json!({ "vertex": "a" }),
            json!({ "vertex": "a", "fragment": "a", "geometry": 3 }),
            json!({ "vertex": "a", "fragment": "a", "samplers": [{}] }),
            json!({ "vertex": "a", "fragment": "a", "uniforms": [
                { "name": "x", "type": "float", "count": 3, "values": [1, 2] }
            ] }),
            json!({ "vertex": "a", "fragment": "a", "uniforms": [
                { "name": "x", "type": "float", "count": 0, "values": [] }
            ] }),
        ] {
            assert_eq!(ShaderDefinition::parse("a", &wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_what_a_shader_has_can_be_set() {
        let holder = holder();
        let names: Vec<_> = holder.values().0.into_keys().collect();
        assert_eq!(
            names,
            ["HdrGlow", "Offset", "RgbEdge", "Steps", "TintColor"]
        );
        assert_eq!(
            holder.uniform("Offset"),
            Some(UniformValue::Floats(vec![0.5; 2]))
        );
        assert!(holder.set_uniform("Offset", UniformValue::Floats(vec![1.0, 2.0])));
        for (name, value) in [
            ("Offset", UniformValue::Floats(vec![1.0])),
            ("Offset", UniformValue::Ints(vec![1, 2])),
            ("ProjMat", UniformValue::Floats(vec![0.0; 16])),
            ("Gone", UniformValue::Ints(vec![1])),
        ] {
            assert!(!holder.set_uniform(name, value), "{name}");
        }
        assert!(holder.set_sampler("Noise", Some("test:textures/a.png".into())));
        assert!(!holder.set_sampler("Sampler0", Some("test:textures/a.png".into())));
        assert!(!holder.set_sampler("Gone", None));

        holder.add_dynamic_uniform("Steps", || UniformValue::Ints(vec![9]));
        holder.add_dynamic_uniform("Offset", || UniformValue::Ints(vec![9]));
        holder.add_dynamic_sampler("Noise", || "test:live".to_owned());
        let (uniforms, samplers) = holder.values();
        assert_eq!(uniforms["Steps"], UniformValue::Ints(vec![9]));
        assert_eq!(uniforms["Offset"], UniformValue::Floats(vec![1.0, 2.0]));
        assert_eq!(samplers["Noise"], "test:live");
        holder.remove_dynamic("Noise");
        assert_eq!(holder.values().1["Noise"], "test:textures/a.png");
    }

    #[test]
    fn what_was_set_is_kept_and_a_bright_colour_keeps_its_brightness() {
        let holder = holder();
        let glow = HDRColor::new(0.5, 0.25, 0.0, 1.0, 4.0);
        assert!(holder.set_hdr_uniform("HdrGlow", &glow));
        let shown = UniformValue::Floats(vec![2.0, 1.0, 0.0, 1.0]);
        assert_eq!(holder.uniform("HdrGlow"), Some(shown.clone()));
        holder.set_uniform("Steps", UniformValue::Ints(vec![7]));
        holder.set_sampler("Noise", Some("test:textures/a.png".into()));
        let saved = holder.save();
        assert_eq!(saved["uniforms"]["Steps"], json!([7]));

        let other = self::holder();
        other.load(&saved);
        assert_eq!(other.save(), saved);
        assert_eq!(other.hdr_uniform("HdrGlow"), glow);

        // Whatever does not fit is as it was.
        let odd = json!({
            "uniforms": { "Steps": [1.5], "Offset": [1], "Gone": [1], "TintColor": "red" },
            "hdrUniforms": { "Gone": glow, "HdrGlow": 3 },
            "samplers": { "Noise": { "type": "target" } },
        });
        let other = self::holder();
        other.load(odd.as_object().unwrap());
        assert_eq!(other.values(), self::holder().values());
        other.load(&CompoundTag::new());
        assert_eq!(other.values(), self::holder().values());

        // From before there were any, the fourth number is how bright it is.
        let old = json!({ "uniforms": { "HdrGlow": [0.5, 0.25, 0.0, 4.0] } });
        other.load(old.as_object().unwrap());
        assert_eq!(other.uniform("HdrGlow"), Some(shown));
        assert_eq!(other.hdr_uniform("HdrGlow"), glow);
    }

    #[test]
    fn a_library_reads_a_shader_once_and_again_when_told() {
        let library = ShaderLibrary::default();
        let holder = library.get("test:glow", &read).unwrap();
        holder.set_uniform("Steps", UniformValue::Ints(vec![7]));
        let nothing = |_: &str, _: &str| None;
        let again = library.get("test:glow", &nothing).unwrap();
        assert_eq!(again.uniform("Steps"), Some(UniformValue::Ints(vec![7])));
        let gone = library.get("test:gone", &read).err();
        assert_eq!(gone, Some(ShaderError::Unknown("test:gone".into())));

        holder.add_dynamic_uniform("Offset", || UniformValue::Floats(vec![8.0, 9.0]));
        let other =
            |namespace: &str, path: &str| Some(read(namespace, path)?.replace("Steps", "Count"));
        library.reload(&other);
        assert_eq!(holder.uniform("Steps"), None);
        assert_eq!(holder.uniform("Count"), Some(UniformValue::Ints(vec![4])));
        assert_eq!(
            holder.values().0["Offset"],
            UniformValue::Floats(vec![8.0, 9.0])
        );
        library.reload(&read);
        let new = library.get("test:glow", &nothing).unwrap();
        assert!(Rc::ptr_eq(&new.0, &holder.0), "it is still the one");
        holder.set_uniform("Steps", UniformValue::Ints(vec![7]));
        library.reload(&read);
        assert_eq!(holder.uniform("Steps"), Some(UniformValue::Ints(vec![7])));

        library.reload(&nothing);
        assert!(library.get("test:glow", &read).is_err(), "it is remembered");
    }

    #[test]
    fn every_uniform_a_user_can_set_has_a_row() {
        let holder = holder();
        let mut group = ConfiguratorGroup::default();
        holder.build_configurator(&mut group);
        let names: Vec<_> = group.configurators.iter().map(|row| &*row.name).collect();
        assert_eq!(
            names,
            [
                "Noise",
                "Steps",
                "Offset",
                "TintColor",
                "RgbEdge",
                "HdrGlow"
            ]
        );
        let edit = |index: usize, value: Value| {
            let row = group.configurators[index].as_value().unwrap();
            assert!(row.edit(value.clone()).is_some(), "{index} {value}");
        };
        edit(0, json!("test:textures/b.png"));
        edit(1, json!(12));
        edit(2, json!([3.0, 4.0]));
        edit(3, json!(0xff00_ff00_u32 as i32));
        edit(4, json!(0xffff_ffff_u32 as i32));
        edit(5, json!(HDRColor::new(0.0, 0.0, 1.0, 1.0, 2.0)));
        let (uniforms, samplers) = holder.values();
        assert_eq!(samplers["Noise"], "test:textures/b.png");
        assert_eq!(uniforms["Steps"], UniformValue::Ints(vec![12]));
        assert_eq!(uniforms["Offset"], UniformValue::Floats(vec![3.0, 4.0]));
        let green = UniformValue::Floats(vec![0.0, 1.0, 0.0, 1.0]);
        assert_eq!(uniforms["TintColor"], green);
        assert_eq!(uniforms["RgbEdge"], UniformValue::Floats(vec![1.0; 3]));
        let blue = UniformValue::Floats(vec![0.0, 0.0, 2.0, 1.0]);
        assert_eq!(uniforms["HdrGlow"], blue);
        let shown = group.configurators[1].as_value().unwrap().value();
        assert_eq!(shown, json!(12));
    }
}
