//! `client.renderer` and `client.model` — blocks and items that look like something other than their model.
//!
//! # A renderer names models
//!
//! As a [texture names an image](crate::gui::texture). In Java `IRenderer` is handed the game's quads, buffers
//! and light, and passes them on to a baked model; of its twenty methods no renderer here does anything else.
//! What is left when the game keeps its models is *which* ones, and where. So a [`Renderer`] is a value:
//!
//! | Java | Here |
//! |---|---|
//! | `IRenderer.EMPTY` | [`Renderer::Empty`] |
//! | `IModelRenderer` | [`Renderer::Model`] |
//! | `RendererGroup` | [`Renderer::Group`] |
//! | `UIResourceRenderer` | [`Renderer::Resource`] |
//! | `@LDLRegisterClient(registry = "ldlib2:renderer")` | [`Renderer::Custom`], and [`RendererRegistry`] to read one |
//!
//! [`Renderer::items`] is what there is to draw, as [`SceneItem`]s, and [`Renderer::models`] what the game has
//! to load for it. Its saved form is Java's, `{"type": …, "data": …}`, which is also what
//! [`ResourceKind::renderers`](crate::editor::resource::kind::ResourceKind::renderers) keeps.
//!
//! # Whose block is whose
//!
//! `IBlockRendererProvider` is a block class that knows its renderer. There are no block classes here, so
//! [`BlockRenderers`] knows it for all of them, and the game asks that for each block it draws. The block that
//! has its renderer in its entity, `RendererBlock`, is one of them.
//!
//! # What was dropped
//!
//! - `useAO`, `useBlockLight`, `isGui3d` and `getParticleTexture`. They say what the model says, and the host
//!   has the model. Of a group it is the first of [`Renderer::models`].
//! - `renderItem`, and `IItemRendererProvider` with its switch against calling itself. An item is drawn as the
//!   same [`Renderer::items`].
//! - `reBakeCustomQuads`, `onPrepareTextureAtlas`, `clearCache`, `EVENT_REGISTERS` and the caches: for the
//!   game's atlas and baker. So are `ModelFactory`'s two bakers, and `LDLRendererModel`, a model that asks the
//!   block's renderer for its quads.
//! - `ModelFactory`'s `ItemTransform`s, which nothing but `LDLRendererModel` has.
//! - `RendererBlockRenderer.renderItem` throws. Here there is just nothing in the block of an item.
//!
//! # Deviations
//!
//! - A resource in itself, by whatever way round, is empty. In Java it runs out of stack. So is what is past a
//!   thousand groups and resources in one.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI};
use std::rc::Rc;

use glam::{DVec3, Mat4, Quat, Vec3};
use serde_json::{Value, json};

use crate::configurator::ui::pictures::{RENDERER_BLOCK, RENDERER_KEY};
use crate::editor::resource::path::ResourcePath;
use crate::editor::ui::scene::shapes::SceneItem;
use crate::gui::texture::texture_location;
use crate::gui::ui::style::values::identifier;
use crate::utils::data::{BlockPos, BlockState, CompoundTag, Direction};
use crate::utils::shape::Aabb;
use crate::utils::virtual_level::BlockGetter;

/// `getViewDistance` — how far away a renderer that draws in every frame is still asked to, in blocks.
const VIEW_DISTANCE: f64 = 64.0;
/// How many renderers may be in each other.
const MAX_DEPTH: usize = 32;
/// How many groups and resources one renderer may be made of. Those that name two others each double at every
/// step.
const MAX_PARTS: usize = 1_000;

/// `BlockEntityRenderer` — the part of a renderer that is not baked, and what it says about itself.
pub trait CustomRenderer {
    /// `annotation().name()` — what it is saved as.
    fn name(&self) -> &str;

    /// `PersistedParser.createCodec` — its own fields.
    fn save(&self) -> CompoundTag {
        CompoundTag::new()
    }

    /// `renderModel` and `render` — what there is to draw, from the corner of the block. `entity` is that of
    /// the block, and `partial_tick` how far it is to the next one.
    fn items(&self, entity: Option<&CompoundTag>, partial_tick: f32) -> Vec<SceneItem>;

    /// `hasBlockEntityRenderer` — whether it changes, and has to be asked in every frame.
    fn is_dynamic(&self) -> bool {
        true
    }

    /// `shouldRenderOffScreen` — whether it is drawn even when the chunk it is in cannot be seen.
    fn draws_off_screen(&self) -> bool {
        false
    }

    /// `getViewDistance`.
    fn view_distance(&self) -> f64 {
        VIEW_DISTANCE
    }

    /// `getRenderBoundingBox` — around all it draws, from the corner of the block.
    fn bounds(&self) -> Aabb {
        Aabb::new(DVec3::ZERO, DVec3::ONE)
    }
}

/// `IRenderer`.
#[derive(Clone, Default)]
pub enum Renderer {
    /// `EMPTY`, and what cannot be read.
    #[default]
    Empty,
    /// A model file, by its name: `minecraft:block/furnace`.
    Model(String),
    /// All of these at once.
    Group(Vec<Renderer>),
    /// Whatever the resource at this path is.
    Resource(ResourcePath),
    /// One of a mod's own.
    Custom(Rc<dyn CustomRenderer>),
}

/// Whoever has the resources: [`IRendererResource.getResource`](ResourcePath), as it is saved.
pub type ResourceSource<'a> = &'a dyn Fn(&ResourcePath) -> Option<Value>;

/// `LDLib2Registries.RENDERERS` — how a [`CustomRenderer`] is read, by its name.
#[derive(Default)]
pub struct RendererRegistry(BTreeMap<String, ReadRenderer>);

type ReadRenderer = Box<dyn Fn(&CompoundTag) -> Option<Rc<dyn CustomRenderer>>>;

impl RendererRegistry {
    /// `@LDLRegisterClient`. False when the name is taken.
    pub fn register(
        &mut self,
        name: &str,
        read: impl Fn(&CompoundTag) -> Option<Rc<dyn CustomRenderer>> + 'static,
    ) -> bool {
        let is_new = !BUILT_IN.contains(&name) && !self.0.contains_key(name);
        if is_new {
            self.0.insert(name.to_owned(), Box::new(read));
        }
        is_new
    }

    /// `deserializeWrapper`. [`Renderer::Empty`] for what is not one.
    pub fn read(&self, saved: &Value) -> Renderer {
        self.read_at(saved, 0)
    }

    fn read_at(&self, saved: &Value, depth: usize) -> Renderer {
        if depth >= MAX_DEPTH {
            return Renderer::Empty;
        }
        let data = &saved["data"];
        let renderer = match saved["type"].as_str().unwrap_or_default() {
            "json_model" => {
                let location = data["modelLocation"].as_str();
                location.and_then(identifier).map(Renderer::Model)
            }
            "renderer_group" => {
                let all = data["renderers"].as_array().into_iter().flatten();
                let read = all.map(|one| self.read_at(one, depth + 1));
                Some(Renderer::Group(read.collect()))
            }
            "ui_resource_renderer" => {
                let path = serde_json::from_value(data["resourcePath"].clone());
                path.ok().map(Renderer::Resource)
            }
            name => self.0.get(name).and_then(|read| {
                let own = read(data.as_object().unwrap_or(&CompoundTag::new()))?;
                Some(Renderer::Custom(own))
            }),
        };
        renderer.unwrap_or_default()
    }
}

const BUILT_IN: [&str; 4] = [
    "empty",
    "json_model",
    "renderer_group",
    "ui_resource_renderer",
];

impl Renderer {
    /// `serializeWrapper`. Null for [`Self::Empty`], as a resource has it.
    pub fn save(&self) -> Value {
        let (name, data) = match self {
            Self::Empty => return Value::Null,
            Self::Model(location) => ("json_model", json!({ "modelLocation": location })),
            Self::Group(all) => {
                let all: Vec<_> = all.iter().map(Self::save).collect();
                ("renderer_group", json!({ "renderers": all }))
            }
            Self::Resource(path) => ("ui_resource_renderer", json!({ "resourcePath": path })),
            Self::Custom(own) => (own.name(), Value::Object(own.save())),
        };
        json!({ "type": name, "data": data })
    }

    /// The renderers this comes down to: groups opened up, and resources looked up.
    fn flatten(&self, registry: &RendererRegistry, resources: ResourceSource<'_>) -> Vec<Self> {
        fn go(
            own: &Renderer,
            registry: &RendererRegistry,
            resources: ResourceSource<'_>,
            open: &mut Vec<ResourcePath>,
            left: &mut usize,
            all: &mut Vec<Renderer>,
        ) {
            let Some(next) = left.checked_sub(1) else {
                return;
            };
            *left = next;
            match own {
                Renderer::Empty => {}
                Renderer::Group(parts) => {
                    for part in parts {
                        go(part, registry, resources, open, left, all);
                    }
                }
                Renderer::Resource(path) => {
                    if open.len() < MAX_DEPTH
                        && !open.contains(path)
                        && let Some(saved) = resources(path)
                    {
                        open.push(path.clone());
                        go(&registry.read(&saved), registry, resources, open, left, all);

                        open.pop();
                    }
                }
                Renderer::Model(_) | Renderer::Custom(_) => all.push(own.clone()),
            }
        }
        let mut all = Vec::new();
        let (open, left) = (&mut Vec::new(), &mut { MAX_PARTS });
        go(self, registry, resources, open, left, &mut all);
        all
    }

    /// `onAdditionalModel` — the models it takes, for the game to load. The first says how the block is lit
    /// and what its particles are.
    pub fn models(
        &self,
        registry: &RendererRegistry,
        resources: ResourceSource<'_>,
    ) -> Vec<String> {
        let all = self.flatten(registry, resources).into_iter();
        let models = all.flat_map(|own| match own {
            Self::Model(location) => vec![location],
            Self::Custom(own) => {
                let items = own.items(None, 0.0).into_iter();
                let models = items.filter_map(|item| match item {
                    SceneItem::Model { location, .. } => Some(location),
                    _ => None,
                });
                models.collect()
            }
            _ => Vec::new(),
        });
        let mut known: Vec<String> = Vec::new();
        for model in models {
            if !known.contains(&model) {
                known.push(model);
            }
        }
        known
    }

    /// `asBlockEntityRenderer`, as far as there is one: see [`Dynamic`]. `None` when it never changes.
    pub fn dynamic(
        &self,
        registry: &RendererRegistry,
        resources: ResourceSource<'_>,
    ) -> Option<Dynamic> {
        let all = self.flatten(registry, resources).into_iter();
        let dynamic = all.filter_map(|own| match own {
            Self::Custom(own) if own.is_dynamic() => Some(Dynamic {
                draws_off_screen: own.draws_off_screen(),
                view_distance: own.view_distance(),
                bounds: own.bounds(),
            }),
            _ => None,
        });
        dynamic.reduce(Dynamic::and)
    }

    /// `renderModel` and `render` — what to draw for a block at the origin, whose model is turned to `front`.
    pub fn items(
        &self,
        view: &RenderView<'_>,
        front: Direction,
        entity: Option<&CompoundTag>,
        partial_tick: f32,
    ) -> Vec<SceneItem> {
        let turned = turned_to(front);
        let all = self.flatten(view.registry, view.resources).into_iter();
        let items = all.flat_map(|own| match own {
            Self::Model(location) => vec![SceneItem::Model {
                location,
                at: Mat4::IDENTITY,
            }],
            Self::Custom(own) => own.items(entity, partial_tick),
            _ => Vec::new(),
        });
        items.map(|item| item.moved(turned)).collect()
    }
}

/// What finding out what a renderer draws takes.
#[derive(Clone, Copy)]
pub struct RenderView<'a> {
    /// How to read a mod's own.
    pub registry: &'a RendererRegistry,
    /// The editor's resources.
    pub resources: ResourceSource<'a>,
}

/// `ATESRRendererProvider` — what the game wants to know about a renderer before it asks it in every frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dynamic {
    /// `shouldRenderOffScreen`.
    pub draws_off_screen: bool,
    /// `getViewDistance`.
    pub view_distance: f64,
    /// `getRenderBoundingBox`, from the corner of the block.
    pub bounds: Aabb,
}

impl Dynamic {
    /// Both, as `RendererGroup` has it.
    fn and(self, other: Self) -> Self {
        Self {
            draws_off_screen: self.draws_off_screen || other.draws_off_screen,
            view_distance: self.view_distance.max(other.view_distance),
            bounds: Aabb::new(
                self.bounds.min.min(other.bounds.min),
                self.bounds.max.max(other.bounds.max),
            ),
        }
    }

    /// `shouldRender` — whether a block is near enough to the camera.
    pub fn is_near(&self, block: BlockPos, camera: DVec3) -> bool {
        let middle = block.as_dvec3() + DVec3::splat(0.5);
        middle.distance_squared(camera) < self.view_distance * self.view_distance
    }
}

/// `IBlockRendererProvider` — a block that is drawn by a renderer.
pub struct BlockRenderer {
    /// `getRenderer`.
    pub renderer: Box<dyn Fn(&BlockState) -> Renderer>,
    /// `getModelState` — which way the front of the model goes. Java has a turn and whether the texture stays,
    /// and all there are of the first are these six.
    pub front: Box<dyn Fn(&BlockState) -> Direction>,
}

/// The blocks that have a renderer.
#[derive(Default)]
pub struct BlockRenderers {
    /// `LDLib2Registries.RENDERERS`.
    pub registry: RendererRegistry,
    blocks: BTreeMap<String, BlockRenderer>,
}

impl BlockRenderers {
    /// Has a block drawn by `renderer`, its front north. False when it has one.
    pub fn add(
        &mut self,
        block: &str,
        renderer: impl Fn(&BlockState) -> Renderer + 'static,
    ) -> bool {
        self.add_turned(block, renderer, |_| Direction::North)
    }

    /// The same for a block that can be turned.
    pub fn add_turned(
        &mut self,
        block: &str,
        renderer: impl Fn(&BlockState) -> Renderer + 'static,
        front: impl Fn(&BlockState) -> Direction + 'static,
    ) -> bool {
        let is_new = block != RENDERER_BLOCK && !self.blocks.contains_key(block);
        if is_new {
            let own = BlockRenderer {
                renderer: Box::new(renderer),
                front: Box::new(front),
            };
            self.blocks.insert(block.to_owned(), own);
        }
        is_new
    }

    /// `ATESRRendererProvider.getRenderer` — what draws the block at a place, and which way its front goes.
    /// `None` for a block the game draws itself.
    pub fn at(&self, level: &dyn BlockGetter, pos: BlockPos) -> Option<(Renderer, Direction)> {
        let state = level.block_state(pos);
        if state.name == RENDERER_BLOCK {
            let entity = level.block_entity(pos);
            let saved = entity.as_ref().and_then(|entity| entity.get(RENDERER_KEY));
            let renderer = saved.map(|saved| self.registry.read(saved));
            return Some((renderer.unwrap_or_default(), Direction::North));
        }
        let own = self.blocks.get(&state.name)?;
        Some(((own.renderer)(&state), (own.front)(&state)))
    }
}

/// `getLightMap` — the light of a block as the game's shaders take it: how much of the sky's, from 0 to 15,
/// and of that of blocks, no less than it gives off itself.
pub fn light_map(sky: u32, block: u32, emitted: u32, is_emissive: bool) -> u32 {
    if is_emissive {
        return 0x00f0_00f0;
    }
    sky.min(15) << 20 | block.max(emitted).min(15) << 4
}

// ---- turning ----

/// `getRotation` and `getQuaternion` — turns a block around its middle, so that its north goes to `front`.
pub fn turned_to(front: Direction) -> Mat4 {
    let turn = match front {
        Direction::North => Quat::IDENTITY,
        Direction::East => Quat::from_rotation_y(-FRAC_PI_2),
        Direction::South => Quat::from_rotation_y(PI),
        Direction::West => Quat::from_rotation_y(FRAC_PI_2),
        Direction::Up => Quat::from_rotation_x(FRAC_PI_2),
        Direction::Down => Quat::from_rotation_x(-FRAC_PI_2),
    };
    let middle = Vec3::splat(0.5);
    Mat4::from_translation(middle) * Mat4::from_quat(turn) * Mat4::from_translation(-middle)
}

/// `modelFacing` — which side of a model is on `side` of a block whose front is `front`.
pub fn model_side(side: Direction, front: Direction) -> Direction {
    let back = turned_to(front).inverse();
    Direction::nearest(back.transform_vector3(side.normal().as_vec3()))
}

/// `moveToFace` and `rotateToFace` — from a plane with x to the right and y down to a face of a block, seen from
/// outside. Its origin is the middle of the face, and `spin` is which way up goes: not said is north, as on
/// the walls.
pub fn face_pose(corner: Vec3, face: Direction, spin: Option<Direction>) -> Mat4 {
    let middle = corner + Vec3::splat(0.5) + face.normal().as_vec3() * 0.5;
    let quarter = |spin: Option<Direction>| match spin {
        Some(Direction::East) => FRAC_PI_2,
        Some(Direction::South) => PI,
        Some(Direction::West) => -FRAC_PI_2,
        _ => 0.0,
    };
    let flat = Vec3::new(1.0, -1.0, 1.0);
    let (scale, turn, spin) = match face {
        Direction::Up => (flat, Quat::from_rotation_x(FRAC_PI_2), quarter(spin)),
        // Seen from below it is the other way round.
        Direction::Down => {
            let spin = spin.map(|spin| match spin {
                Direction::North => Direction::South,
                Direction::South => Direction::North,
                other => other,
            });
            (flat, Quat::from_rotation_x(-FRAC_PI_2), quarter(spin))
        }
        Direction::East => (-Vec3::ONE, Quat::from_rotation_y(-FRAC_PI_2), quarter(spin)),
        Direction::West => (-Vec3::ONE, Quat::from_rotation_y(FRAC_PI_2), quarter(spin)),
        Direction::North => (-Vec3::ONE, Quat::IDENTITY, quarter(spin)),
        Direction::South => (-Vec3::ONE, Quat::from_rotation_y(PI), quarter(spin)),
    };
    Mat4::from_translation(middle)
        * Mat4::from_scale(scale)
        * Mat4::from_quat(turn * Quat::from_rotation_z(spin))
}

/// `getModelFromFile` — `namespace:block/foo` for `…/assets/namespace/models/block/foo.json`. `None` for a file
/// that is no model.
pub fn model_location(file: &str) -> Option<String> {
    let location = texture_location(file)?;
    let (namespace, path) = location.split_once(':')?;
    let model = path.strip_prefix("models/")?.strip_suffix(".json")?;
    (!model.is_empty()).then(|| format!("{namespace}:{model}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configurator::ui::pictures::level_with;

    const FURNACE: &str = "minecraft:block/furnace";

    /// Spins, and says how fast.
    struct Spinner(f32);

    impl CustomRenderer for Spinner {
        fn name(&self) -> &str {
            "test:spinner"
        }

        fn save(&self) -> CompoundTag {
            [("speed".to_owned(), json!(self.0))].into_iter().collect()
        }

        fn items(&self, entity: Option<&CompoundTag>, partial_tick: f32) -> Vec<SceneItem> {
            let is_off = entity.is_some_and(|entity| entity.contains_key("off"));
            let turn = Mat4::from_rotation_y(if is_off { 0.0 } else { self.0 * partial_tick });
            vec![SceneItem::Model {
                location: "test:wheel".to_owned(),
                at: turn,
            }]
        }

        fn view_distance(&self) -> f64 {
            10.0
        }

        fn bounds(&self) -> Aabb {
            Aabb::new(DVec3::NEG_ONE, DVec3::ONE)
        }
    }

    fn registry() -> RendererRegistry {
        let mut registry = RendererRegistry::default();
        let read = |data: &CompoundTag| {
            let speed = data.get("speed")?.as_f64()? as f32;
            Some(Rc::new(Spinner(speed)) as Rc<dyn CustomRenderer>)
        };
        assert!(registry.register("test:spinner", read));
        assert!(!registry.register("test:spinner", read));
        assert!(!registry.register("json_model", read));
        registry
    }

    fn model(location: &str) -> Value {
        json!({ "type": "json_model", "data": { "modelLocation": location } })
    }

    fn nothing(_: &ResourcePath) -> Option<Value> {
        None
    }

    #[test]
    fn a_renderer_is_read_as_it_was_saved() {
        let registry = registry();
        let path = ResourcePath::new("built-in", "wheel").unwrap();
        let group = Renderer::Group(vec![
            Renderer::Model(FURNACE.to_owned()),
            Renderer::Empty,
            Renderer::Resource(path),
            Renderer::Custom(Rc::new(Spinner(2.0))),
        ]);
        let saved = group.save();
        assert_eq!(saved["data"]["renderers"][0], model(FURNACE));
        assert_eq!(registry.read(&saved).save(), saved);
        for wrong in [
            json!(null),
            json!("stone"),
            json!({ "type": "test:gone", "data": {} }),
            json!({ "type": "test:spinner" }),
            model("not a location"),
            json!({ "type": "ui_resource_renderer", "data": {} }),
        ] {
            assert_eq!(registry.read(&wrong).save(), Value::Null, "{wrong}");
        }
        let deep = (0..100).fold(
            model(FURNACE),
            |inner, _| json!({ "type": "renderer_group", "data": { "renderers": [inner] } }),
        );
        assert!(registry.read(&deep).models(&registry, &nothing).is_empty());
    }

    #[test]
    fn a_group_and_a_resource_are_what_is_in_them() {
        let registry = registry();
        let path = |name: &str| ResourcePath::new("built-in", name).unwrap();
        let (own, loop_) = (path("own"), path("loop"));
        let group = Renderer::Group(vec![
            Renderer::Resource(own.clone()),
            Renderer::Resource(loop_.clone()),
            Renderer::Custom(Rc::new(Spinner(1.0))),
            Renderer::Model(FURNACE.to_owned()),
        ]);
        let resources = |asked: &ResourcePath| {
            if *asked == own {
                Some(model("test:own"))
            } else {
                let parts = vec![
                    Renderer::Resource(loop_.clone()),
                    Renderer::Model(FURNACE.to_owned()),
                ];
                (*asked == loop_).then(|| Renderer::Group(parts).save())
            }
        };
        let models = group.models(&registry, &resources);
        assert_eq!(models, ["test:own", FURNACE, "test:wheel"]);
        let view = RenderView {
            registry: &registry,
            resources: &resources,
        };
        let items = group.items(&view, Direction::North, None, 0.5);
        assert_eq!(items.len(), 4);

        let dynamic = group.dynamic(&registry, &resources).unwrap();
        assert!(!dynamic.draws_off_screen);
        assert_eq!(dynamic.bounds.min, DVec3::NEG_ONE);
        let block = BlockPos::new(3, 0, 0);
        assert!(dynamic.is_near(block, DVec3::new(13.0, 0.5, 0.5)));
        assert!(!dynamic.is_near(block, DVec3::new(13.5, 0.5, 0.5)));
        let still = Renderer::Model(FURNACE.to_owned());
        assert_eq!(still.dynamic(&registry, &resources), None);
        assert_eq!(Renderer::Empty.dynamic(&registry, &resources), None);
    }

    #[test]
    fn resources_that_name_two_others_each_cannot_go_on_without_end() {
        let registry = registry();
        let path = |at: usize| ResourcePath::new("built-in", &format!("r{at}")).unwrap();
        let resources = |asked: &ResourcePath| {
            let at = (0..30).find(|at| path(*at) == *asked)?;
            let next = Renderer::Resource(path(at + 1));
            Some(Renderer::Group(vec![next.clone(), next, Renderer::Model("a:a".into())]).save())
        };
        let view = RenderView {
            registry: &registry,
            resources: &resources,
        };
        let items = Renderer::Resource(path(0)).items(&view, Direction::North, None, 0.0);
        assert!(!items.is_empty() && items.len() < MAX_PARTS);
    }

    #[test]
    fn a_block_is_drawn_by_what_was_said_about_it() {
        let mut blocks = BlockRenderers {
            registry: registry(),
            ..BlockRenderers::default()
        };
        let front = |state: &BlockState| match state.properties.get("facing") {
            Some(facing) if facing == "up" => Direction::Up,
            _ => Direction::North,
        };
        let renderer = |_: &BlockState| Renderer::Model(FURNACE.to_owned());
        assert!(blocks.add_turned("test:oven", renderer, front));
        assert!(!blocks.add("test:oven", |_| Renderer::Empty));
        assert!(!blocks.add(RENDERER_BLOCK, |_| Renderer::Empty));

        let mut state = BlockState::of("test:oven");
        state.properties.insert("facing".into(), "up".into());
        let level = move |pos: BlockPos| match pos.x {
            0 => state.clone(),
            _ => BlockState::of("minecraft:stone"),
        };
        let (own, front) = blocks.at(&level, BlockPos::ZERO).unwrap();
        assert_eq!((own.save(), front), (model(FURNACE), Direction::Up));
        assert!(blocks.at(&level, BlockPos::X).is_none());

        // The block that has its renderer with it.
        let level = level_with(&model("test:own"));
        let (own, _) = blocks.at(&level, BlockPos::ZERO).unwrap();
        assert_eq!(own.save(), model("test:own"));
        let empty = level_with(&Value::Null);
        assert_eq!(
            blocks.at(&empty, BlockPos::ZERO).unwrap().0.save(),
            Value::Null
        );
    }

    /// `ModelFactory.modelFacing`, branch by branch.
    fn java_side(side: Direction, front: Direction) -> Direction {
        use Direction::{Down, East, North, South, Up, West};
        let turn = |side: Direction, around: [Direction; 4]| {
            let place = around.iter().position(|other| *other == side);
            place.map_or(side, |place| around[(place + 1) % 4])
        };
        match (front, side) {
            (front, side) if side == front => North,
            (North, side) => side,
            (South, Up | Down) | (East, Up | Down) | (West, Up | Down) => side,
            (South, side) => side.opposite(),
            (East, side) => turn(side, [North, West, South, East]),
            (West, side) => turn(side, [North, East, South, West]),
            (Up, Down) | (Down, Up) => South,
            (Up, South) | (Down, North) => Up,
            (Up, North) | (Down, South) => Down,
            (_, side) => side,
        }
    }

    #[test]
    fn a_turned_model_has_its_sides_where_java_has_them() {
        for front in Direction::VALUES {
            let north = turned_to(front).transform_vector3(Vec3::NEG_Z);
            assert_eq!(Direction::nearest(north), front);
            let middle = turned_to(front).transform_point3(Vec3::splat(0.5));
            assert!(middle.abs_diff_eq(Vec3::splat(0.5), 1e-6));
            for side in Direction::VALUES {
                let own = model_side(side, front);
                assert_eq!(own, java_side(side, front), "{side:?} of {front:?}");
            }
        }
    }

    #[test]
    fn what_is_drawn_on_a_face_is_read_from_outside() {
        for face in Direction::VALUES {
            let pose = face_pose(Vec3::ZERO, face, None);
            let normal = face.normal().as_vec3();
            let middle = pose.transform_point3(Vec3::ZERO);
            assert!(middle.abs_diff_eq(Vec3::splat(0.5) + normal * 0.5, 1e-6));
            let (right, down) = (
                pose.transform_vector3(Vec3::X),
                pose.transform_vector3(Vec3::Y),
            );
            // Right and down, seen from in front, turn into the face.
            let into = right.cross(down);
            assert!(into.abs_diff_eq(-normal, 1e-6), "{face:?}: {into}");
            if face.normal().y == 0 {
                assert!(down.abs_diff_eq(Vec3::NEG_Y, 1e-6), "{face:?}: {down}");
            }
            let spun = face_pose(Vec3::ZERO, face, Some(Direction::East));
            assert!(spun.transform_vector3(Vec3::X).dot(right).abs() < 1e-6);
        }
    }

    #[test]
    fn light_and_names_are_as_the_game_has_them() {
        assert_eq!(light_map(15, 0, 0, false), 15 << 20);
        assert_eq!(light_map(3, 4, 9, false), 3 << 20 | 9 << 4);
        assert_eq!(light_map(99, 99, 0, false), 0x00f0_00f0);
        assert_eq!(light_map(0, 0, 0, true), 15_728_880);
        let name = |file: &str| model_location(file);
        let wanted = Some("demo:block/a".to_owned());
        assert_eq!(name("C:\\x\\assets\\demo\\models\\block\\a.json"), wanted);
        for wrong in ["assets/demo/a.json", "assets/demo/models/a.png", "a.json"] {
            assert_eq!(name(wrong), None);
        }
        assert_eq!(name("assets/demo/models/.json"), None);
    }
}
