//! `utils.virtuallevel` — a world with no world in it, for showing blocks in an interface.
//!
//! The Java is six classes because the scene renderer asks for a `Level`, and a `Level` asks for a
//! chunk source, chunks, a light engine, an entity manager and three dozen overrides, most of them
//! empty. Under all of it is a map from positions to blocks, which is [`VirtualLevel`], and the
//! question the renderer puts to it, which is [`BlockGetter`].
//!
//! | Java | Rust |
//! |---|---|
//! | `DummyWorld`, `TrackedDummyWorld` | [`VirtualLevel`]; nothing in the library makes the first without the second |
//! | `VirtualChunk` | [`VirtualLevel::set_block`]. It adds lighting to a chunk, which is [`LIGHT_LEVEL`], and the set of filled blocks, which is the map's keys |
//! | `DummyChunkSource` | gone; a map of blocks has no chunks to make |
//! | `FacadeBlockAndTintGetter` | [`Facade`], the two answers it changes out of twenty-eight |
//! | `WrappedClientWorld` | gone; it forwards every call, so that a particle can be handed a `ClientLevel` |
//!
//! # What the caller does instead
//!
//! - Ticking. `tickWorld` runs live entities, block entities and particles, and here an entity is
//!   an [`EntityInfo`] and a block entity its saved data. Whoever made the live ones ticks them.
//! - Particles. The level only passes a `ParticleManager` along to the renderer that owns it.
//! - Fluids and tints, which come from the block state, and for a tint also the biome: [`BIOME`],
//!   or the real level's when there is one.
//! - `clip`, which is
//!   [`RayTraceHelper::ray_trace_range`](super::ray::RayTraceHelper::ray_trace_range) given the
//!   shapes of this level's blocks.
//!
//! `addBlocks` is a loop over [`VirtualLevel::add_block`], and `removeBlock` is
//! [`VirtualLevel::set_block`] with air.
//!
//! The rest of `DummyWorld` answers a question only the game asks: sounds, recipes, maps, scores,
//! potions, tick queues, game events, feature flags and the time of day.
//!
//! # Deviations
//!
//! - There is no build height. The Java is an overworld, and silently drops a block below -64 or
//!   above 319.
//! - A level that [looks at another](VirtualLevel::over) refuses to be written to. In Java the
//!   write goes through, into the client's real world.
//! - `cave_air` is not kept. The Java remembers it, but does not count it as filled.
//! - [`VirtualLevel::add_block`] fills in the block entity of a block the filter hides. In Java the
//!   filter hides the entity from `addBlock` as well, so the data is lost.
//! - A window shows its own entities only. In Java it shows the other level's when that is a
//!   `DummyWorld`, which is never put behind a window by the library.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use glam::DVec3;

use super::data::{BlockInfo, BlockPos, BlockState, CompoundTag, Direction, EntityInfo};
use super::shape::Aabb;

/// `getBrightness` and `getRawBrightness` — block light and sky light alike, everywhere.
///
/// `prepareLighting` fills the light engine of each chunk with this, for whoever asks that instead.
pub const LIGHT_LEVEL: i32 = 15;

/// `getUncachedNoiseBiome` — the biome everywhere, for tinting grass and water.
pub const BIOME: &str = "minecraft:plains";

const AIR: &str = "minecraft:air";

/// `net.minecraft.world.level.BlockGetter`, as far as the library asks it anything.
///
/// A closure from a position to a [`BlockState`] is one, with no block entities.
pub trait BlockGetter {
    /// `getBlockState` — air where there is nothing.
    fn block_state(&self, pos: BlockPos) -> BlockState;

    /// `getBlockEntity` — the block entity's saved data.
    fn block_entity(&self, _pos: BlockPos) -> Option<CompoundTag> {
        None
    }
}

impl<F: Fn(BlockPos) -> BlockState> BlockGetter for F {
    fn block_state(&self, pos: BlockPos) -> BlockState {
        self(pos)
    }
}

/// So that a level can go on changing while a [`Facade`] or a [window](VirtualLevel::over) looks at
/// it.
impl<G: BlockGetter> BlockGetter for RefCell<G> {
    fn block_state(&self, pos: BlockPos) -> BlockState {
        self.borrow().block_state(pos)
    }

    fn block_entity(&self, pos: BlockPos) -> Option<CompoundTag> {
        self.borrow().block_entity(pos)
    }
}

/// `FacadeBlockAndTintGetter` — another level with one block replaced, for a cover that wants to be
/// drawn as the block it imitates.
///
/// The Java takes the fluid at [`Facade::pos`] from the parent all the same. Here a fluid is read
/// off the block state, so it is the imitated block's.
pub struct Facade<'a> {
    /// `parent`.
    pub parent: &'a dyn BlockGetter,
    /// `pos` — the block to replace.
    pub pos: BlockPos,
    /// `state` — what to replace it with.
    pub state: BlockState,
    /// `tile`. With `None` there is no block entity at [`Facade::pos`], whatever the parent has
    /// there.
    pub block_entity: Option<CompoundTag>,
}

impl BlockGetter for Facade<'_> {
    fn block_state(&self, pos: BlockPos) -> BlockState {
        if pos == self.pos {
            self.state.clone()
        } else {
            self.parent.block_state(pos)
        }
    }

    fn block_entity(&self, pos: BlockPos) -> Option<CompoundTag> {
        if pos == self.pos {
            self.block_entity.clone()
        } else {
            self.parent.block_entity(pos)
        }
    }
}

struct Placed {
    state: BlockState,
    entity: Option<CompoundTag>,
}

/// `TrackedDummyWorld` — blocks and entities to show, or a window onto a level that has some.
#[derive(Default)]
pub struct VirtualLevel {
    blocks: HashMap<BlockPos, Placed>,
    entities: Vec<EntityInfo>,
    /// `proxyWorld`.
    level: Option<Weak<dyn BlockGetter>>,
    /// `setBlockFilter` — a position this refuses reads as air. It hides a block and does not
    /// remove it, so [`VirtualLevel::filled_blocks`] and [`VirtualLevel::bounds`] still count it.
    pub block_filter: Option<Box<dyn Fn(BlockPos) -> bool>>,
}

impl VirtualLevel {
    /// `new TrackedDummyWorld()` — an empty level.
    pub fn new() -> Self {
        Self::default()
    }

    /// `new TrackedDummyWorld(level)` — a window onto another level's blocks.
    ///
    /// The level is not kept alive. Once it is gone this is an ordinary level with nothing in it.
    /// The entities are this level's own throughout.
    pub fn over<L: BlockGetter + 'static>(level: &Rc<L>) -> Self {
        let level = Rc::downgrade(level);
        Self {
            level: Some(level),
            ..Self::default()
        }
    }

    /// `getShade` — how bright a face is by the way it points, or 1 when shading is off.
    ///
    /// These are not the overworld's numbers. There the bottom is half as bright as the top, and
    /// here the two are the same.
    pub const fn shade(face: Direction, is_shaded: bool) -> f32 {
        if !is_shaded {
            return 1.0;
        }
        match face {
            Direction::Down | Direction::Up => 0.9,
            Direction::North | Direction::South => 0.8,
            Direction::West | Direction::East => 0.6,
        }
    }

    /// `setBlockAndUpdate` — returns whether that changed anything. Air removes the block.
    ///
    /// The block entity goes with its block, and stays when only the block's properties change.
    pub fn set_block(&mut self, pos: BlockPos, state: BlockState) -> bool {
        if self.window().is_some() {
            return false;
        }
        if is_air(&state) {
            return self.blocks.remove(&pos).is_some();
        }
        let entity = match self.blocks.get_mut(&pos) {
            Some(placed) if placed.state == state => return false,
            Some(placed) if placed.state.name == state.name => placed.entity.take(),
            _ => None,
        };
        self.blocks.insert(pos, Placed { state, entity });
        true
    }

    /// `addBlock` — place a block, and its block entity with [`BlockInfo::post_entity`] applied.
    ///
    /// Returns whether the block is there now. An info of air is passed over, and leaves whatever
    /// was at `pos` alone.
    pub fn add_block(&mut self, pos: BlockPos, info: &BlockInfo) -> bool {
        if info.block_state.name == AIR {
            return false;
        }
        self.set_block(pos, info.block_state.clone());
        let Some(placed) = self.blocks.get_mut(&pos) else {
            return false;
        };
        if info.has_block_entity {
            info.post_entity(placed.entity.get_or_insert_default());
        }
        true
    }

    /// `isFilledBlock`.
    pub fn is_filled_block(&self, pos: BlockPos) -> bool {
        self.blocks.contains_key(&pos)
    }

    /// `getFilledBlocks` — where the blocks are, in no particular order.
    pub fn filled_blocks(&self) -> impl Iterator<Item = BlockPos> {
        self.blocks.keys().copied()
    }

    /// `getBounds` — the box around every filled block, each of which reaches one past its
    /// position.
    ///
    /// `None` when there are none, where the Java answers with an empty box at the origin.
    pub fn bounds(&self) -> Option<Aabb> {
        self.filled_blocks()
            .map(|pos| Aabb {
                min: pos.as_dvec3(),
                max: pos.as_dvec3() + DVec3::ONE,
            })
            .reduce(|a, b| Aabb {
                min: a.min.min(b.min),
                max: a.max.max(b.max),
            })
    }

    /// `addEntity` — an entity already here with the same id is replaced.
    pub fn add_entity(&mut self, entity: EntityInfo) {
        self.remove_entity(entity.id);
        self.entities.push(entity);
    }

    /// `removeEntity`.
    pub fn remove_entity(&mut self, id: i32) -> Option<EntityInfo> {
        let index = self.entities.iter().position(|entity| entity.id == id)?;
        Some(self.entities.remove(index))
    }

    /// `getEntity`.
    pub fn entity(&self, id: i32) -> Option<&EntityInfo> {
        self.entities.iter().find(|entity| entity.id == id)
    }

    /// `getAllRenderedEntities` — in the order they were added.
    pub fn entities(&self) -> &[EntityInfo] {
        &self.entities
    }

    /// `clear` — remove every block and entity. The filter stays.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.entities.clear();
    }

    /// The level this one looks at, if it looks at one that still exists.
    fn window(&self) -> Option<Rc<dyn BlockGetter>> {
        self.level.as_ref()?.upgrade()
    }

    fn is_hidden(&self, pos: BlockPos) -> bool {
        self.block_filter.as_ref().is_some_and(|shows| !shows(pos))
    }
}

impl BlockGetter for VirtualLevel {
    fn block_state(&self, pos: BlockPos) -> BlockState {
        if self.is_hidden(pos) {
            return BlockState::default();
        }
        match self.window() {
            Some(level) => level.block_state(pos),
            None => match self.blocks.get(&pos) {
                Some(placed) => placed.state.clone(),
                None => BlockState::default(),
            },
        }
    }

    fn block_entity(&self, pos: BlockPos) -> Option<CompoundTag> {
        if self.is_hidden(pos) {
            return None;
        }
        match self.window() {
            Some(level) => level.block_entity(pos),
            None => self.blocks.get(&pos)?.entity.clone(),
        }
    }
}

/// `BlockState.isAir()` for the game's own three. Only the registry knows about a mod's.
fn is_air(state: &BlockState) -> bool {
    matches!(
        state.name.as_str(),
        AIR | "minecraft:cave_air" | "minecraft:void_air"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ray::RayTraceHelper;
    use serde_json::json;
    use std::cell::Cell;
    use std::collections::HashSet;

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn block(name: &str) -> BlockState {
        BlockState::of(format!("minecraft:{name}"))
    }

    fn lit_furnace() -> BlockState {
        let mut state = block("furnace");
        state.properties.insert("lit".into(), "true".into());
        state
    }

    fn tag(value: serde_json::Value) -> CompoundTag {
        value.as_object().unwrap().clone()
    }

    /// A furnace with a block entity holding `data`.
    fn furnace(data: serde_json::Value) -> BlockInfo {
        BlockInfo {
            has_block_entity: true,
            tag: Some(tag(data)),
            ..BlockInfo::of(block("furnace"))
        }
    }

    #[test]
    fn an_empty_level_is_air_all_the_way() {
        let level = VirtualLevel::new();
        for pos in [BlockPos::ZERO, BlockPos::MIN, BlockPos::MAX] {
            assert_eq!(level.block_state(pos), block("air"));
            assert_eq!(level.block_entity(pos), None);
            assert!(!level.is_filled_block(pos));
        }
        assert_eq!(level.filled_blocks().count(), 0);
        assert_eq!(level.bounds(), None);
        assert!(level.entities().is_empty());
    }

    #[test]
    fn one_block_reaches_one_past_its_position() {
        let mut level = VirtualLevel::new();
        assert!(level.set_block(at(-1, -65, 2), block("stone")));
        assert_eq!(level.block_state(at(-1, -65, 2)), block("stone"));
        assert_eq!(level.block_state(at(0, -65, 2)), block("air"));

        let bounds = level.bounds().unwrap();
        assert_eq!(bounds.min, DVec3::new(-1.0, -65.0, 2.0));
        assert_eq!(bounds.max, DVec3::new(0.0, -64.0, 3.0));
    }

    #[test]
    fn bounds_span_every_block_and_shrink_again() {
        let mut level = VirtualLevel::new();
        for pos in [at(3, 0, -2), at(0, 7, 0), at(1, 1, 1)] {
            level.set_block(pos, block("stone"));
        }
        let bounds = level.bounds().unwrap();
        assert_eq!(bounds.min, DVec3::new(0.0, 0.0, -2.0));
        assert_eq!(bounds.max, DVec3::new(4.0, 8.0, 2.0));

        level.set_block(at(0, 7, 0), block("air"));
        assert_eq!(level.bounds().unwrap().max, DVec3::new(4.0, 2.0, 2.0));

        // One past the last position there is.
        level.set_block(BlockPos::MAX, block("stone"));
        let max = level.bounds().unwrap().max;
        assert_eq!(max, DVec3::splat(f64::from(i32::MAX) + 1.0));
    }

    #[test]
    fn setting_a_block_says_whether_it_changed() {
        let mut level = VirtualLevel::new();
        let pos = at(0, 0, 0);
        assert!(!level.set_block(pos, block("air")), "there was nothing");
        assert!(level.set_block(pos, block("furnace")));
        assert!(!level.set_block(pos, block("furnace")));
        assert!(level.set_block(pos, lit_furnace()), "another state of it");
        assert_eq!(level.block_state(pos), lit_furnace());
        assert_eq!(level.filled_blocks().collect::<Vec<_>>(), [pos]);

        for air in ["air", "cave_air", "void_air"] {
            level.set_block(pos, block("stone"));
            assert!(level.set_block(pos, block(air)));
            assert!(!level.is_filled_block(pos));
            assert_eq!(level.block_state(pos), block("air"));
        }
    }

    #[test]
    fn a_block_entity_lives_as_long_as_its_block() {
        let mut level = VirtualLevel::new();
        let pos = at(1, 2, 3);
        assert!(level.add_block(pos, &furnace(json!({ "BurnTime": 20 }))));
        let burning = Some(tag(json!({ "BurnTime": 20 })));
        assert_eq!(level.block_entity(pos), burning);
        assert_eq!(level.block_entity(at(1, 2, 4)), None);

        level.set_block(pos, lit_furnace());
        assert_eq!(level.block_entity(pos), burning, "still the same block");

        level.set_block(pos, block("chest"));
        assert_eq!(level.block_entity(pos), None);

        level.add_block(pos, &furnace(json!({ "BurnTime": 20 })));
        level.set_block(pos, block("air"));
        level.set_block(pos, block("furnace"));
        assert_eq!(level.block_entity(pos), None, "a new furnace");
    }

    #[test]
    fn adding_a_block_again_edits_the_entity_that_is_there() {
        let mut level = VirtualLevel::new();
        let pos = BlockPos::ZERO;
        level.add_block(pos, &furnace(json!({ "BurnTime": 20, "Lock": "key" })));

        let info = BlockInfo {
            post_create: Some(Rc::new(|entity| {
                entity.insert("Seen".into(), json!(true));
            })),
            ..furnace(json!({ "BurnTime": 5 }))
        };
        assert!(level.add_block(pos, &info));
        assert_eq!(
            level.block_entity(pos),
            Some(tag(json!({ "BurnTime": 5, "Lock": "key", "Seen": true })))
        );

        // An entity with nothing in it is still an entity.
        let bare = BlockInfo {
            tag: None,
            ..furnace(json!({}))
        };
        level.add_block(at(1, 0, 0), &bare);
        assert_eq!(level.block_entity(at(1, 0, 0)), Some(CompoundTag::new()));

        // And without the flag there is none, tag or no tag.
        let plain = BlockInfo {
            has_block_entity: false,
            ..furnace(json!({ "BurnTime": 5 }))
        };
        level.add_block(at(2, 0, 0), &plain);
        assert_eq!(level.block_entity(at(2, 0, 0)), None);
    }

    #[test]
    fn adding_air_leaves_the_block_alone() {
        let mut level = VirtualLevel::new();
        level.set_block(BlockPos::ZERO, block("stone"));
        assert!(!level.add_block(BlockPos::ZERO, &BlockInfo::default()));
        assert_eq!(level.block_state(BlockPos::ZERO), block("stone"));

        // The Java only looks for the one kind of air here, so this one does remove it.
        assert!(!level.add_block(BlockPos::ZERO, &BlockInfo::of(block("cave_air"))));
        assert!(!level.is_filled_block(BlockPos::ZERO));
    }

    #[test]
    fn the_filter_hides_a_block_without_removing_it() {
        let mut level = VirtualLevel::new();
        let (shown, hidden) = (at(0, 0, 0), at(5, 0, 0));
        level.add_block(shown, &furnace(json!({ "a": 1 })));
        level.add_block(hidden, &furnace(json!({ "b": 2 })));

        // `Scene` hands over its set of rendered positions, and keeps editing it.
        let core = Rc::new(RefCell::new(HashSet::from([shown])));
        let shared = Rc::clone(&core);
        level.block_filter = Some(Box::new(move |pos| shared.borrow().contains(&pos)));
        assert_eq!(level.block_state(shown), block("furnace"));
        assert_eq!(level.block_state(hidden), block("air"));
        assert_eq!(level.block_entity(hidden), None);
        assert!(level.is_filled_block(hidden));
        assert_eq!(level.bounds().unwrap().max.x, 6.0);

        // The data of a hidden block still arrives.
        level.add_block(hidden, &furnace(json!({ "late": 3 })));
        core.borrow_mut().insert(hidden);
        let whole = Some(tag(json!({ "b": 2, "late": 3 })));
        assert_eq!(level.block_entity(hidden), whole);

        level.block_filter = Some(Box::new(|_| false));
        assert_eq!(level.block_state(shown), block("air"));
        level.block_filter = None;
        assert_eq!(level.block_state(shown), block("furnace"));
    }

    #[test]
    fn a_window_reads_the_other_level_and_never_writes_to_it() {
        let mut real = VirtualLevel::new();
        let pos = at(0, 64, 0);
        real.add_block(pos, &furnace(json!({ "BurnTime": 1 })));
        let real = Rc::new(real);

        let mut window = VirtualLevel::over(&real);
        assert_eq!(window.block_state(pos), block("furnace"));
        assert_eq!(
            window.block_entity(pos),
            Some(tag(json!({ "BurnTime": 1 })))
        );
        assert!(!window.is_filled_block(pos), "it is not this level's block");
        assert_eq!(window.bounds(), None);

        assert!(!window.set_block(pos, block("air")));
        assert!(!window.add_block(at(1, 64, 0), &furnace(json!({}))));
        window.clear();
        assert_eq!(window.block_state(pos), block("furnace"));
        assert_eq!(window.block_state(at(1, 64, 0)), block("air"));

        window.block_filter = Some(Box::new(|_| false));
        assert_eq!(window.block_state(pos), block("air"));
        assert_eq!(window.block_entity(pos), None);
    }

    #[test]
    fn a_window_follows_a_level_that_changes() {
        let real = Rc::new(RefCell::new(VirtualLevel::new()));
        let window = VirtualLevel::over(&real);
        assert_eq!(window.block_state(BlockPos::ZERO), block("air"));

        let info = furnace(json!({ "BurnTime": 1 }));
        real.borrow_mut().add_block(BlockPos::ZERO, &info);
        real.borrow_mut().add_entity(EntityInfo::of(1));
        assert_eq!(window.block_state(BlockPos::ZERO), block("furnace"));
        assert_eq!(window.block_entity(BlockPos::ZERO), info.tag);
        assert!(window.entities().is_empty(), "only its own");
    }

    #[test]
    fn a_window_does_not_keep_its_level_alive() {
        let real = Rc::new(|_: BlockPos| block("stone"));
        let mut window = VirtualLevel::over(&real);
        assert_eq!(window.block_state(BlockPos::ZERO), block("stone"));
        assert_eq!(window.block_entity(BlockPos::ZERO), None);

        drop(real);
        assert_eq!(window.block_state(BlockPos::ZERO), block("air"));
        assert!(window.set_block(BlockPos::ZERO, block("dirt")));
        assert_eq!(window.block_state(BlockPos::ZERO), block("dirt"));
    }

    #[test]
    fn a_facade_replaces_one_block() {
        let mut level = VirtualLevel::new();
        let (pos, beside) = (at(0, 0, 0), at(0, 0, 1));
        level.add_block(pos, &furnace(json!({ "real": 1 })));
        level.add_block(beside, &furnace(json!({ "beside": 1 })));

        let facade = Facade {
            parent: &level,
            pos,
            state: block("stone"),
            block_entity: None,
        };
        assert_eq!(facade.block_state(pos), block("stone"));
        assert_eq!(facade.block_entity(pos), None, "the furnace's is covered");
        assert_eq!(facade.block_state(beside), block("furnace"));
        let untouched = Some(tag(json!({ "beside": 1 })));
        assert_eq!(facade.block_entity(beside), untouched);
        assert_eq!(facade.block_state(at(9, 9, 9)), block("air"));

        // One over another, at the same block.
        let outer = Facade {
            parent: &facade,
            pos,
            state: block("chest"),
            block_entity: Some(tag(json!({ "fake": 1 }))),
        };
        assert_eq!(outer.block_state(pos), block("chest"));
        assert_eq!(outer.block_entity(pos), Some(tag(json!({ "fake": 1 }))));
        assert_eq!(outer.block_entity(beside), untouched);
    }

    #[test]
    fn an_entity_is_replaced_by_the_next_with_its_id() {
        let mut level = VirtualLevel::new();
        let typed = |id, name: &str| EntityInfo {
            entity_type: Some(format!("minecraft:{name}")),
            ..EntityInfo::of(id)
        };
        for entity in [typed(1, "sheep"), typed(2, "item"), typed(1, "cow")] {
            level.add_entity(entity);
        }
        assert_eq!(level.entities(), [typed(2, "item"), typed(1, "cow")]);
        assert_eq!(level.entity(1), Some(&typed(1, "cow")));
        assert_eq!(level.entity(3), None);

        assert_eq!(level.remove_entity(3), None);
        assert_eq!(level.remove_entity(2), Some(typed(2, "item")));
        assert_eq!(level.entities(), [typed(1, "cow")]);
    }

    #[test]
    fn clearing_takes_everything_but_the_filter() {
        let mut level = VirtualLevel::new();
        level.add_block(BlockPos::ZERO, &furnace(json!({ "a": 1 })));
        level.add_entity(EntityInfo::of(1));
        level.block_filter = Some(Box::new(|pos| pos.x == 0));

        level.clear();
        assert_eq!(level.bounds(), None);
        assert_eq!(level.block_state(BlockPos::ZERO), block("air"));
        assert_eq!(level.block_entity(BlockPos::ZERO), None);
        assert!(level.entities().is_empty());

        level.set_block(at(0, 1, 0), block("stone"));
        level.set_block(at(1, 1, 0), block("stone"));
        assert_eq!(level.block_state(at(0, 1, 0)), block("stone"));
        assert_eq!(level.block_state(at(1, 1, 0)), block("air"));
    }

    #[test]
    fn faces_are_shaded_by_axis() {
        let shaded = Direction::VALUES.map(|face| VirtualLevel::shade(face, true));
        assert_eq!(shaded, [0.9, 0.9, 0.8, 0.8, 0.6, 0.6]);
        let unshaded = Direction::VALUES.map(|face| VirtualLevel::shade(face, false));
        assert_eq!(unshaded, [1.0; 6]);
    }

    /// `WorldSceneRenderer.clip`, which is what finds the block under the mouse.
    #[test]
    fn a_ray_finds_the_nearest_block_the_filter_shows() {
        let mut level = VirtualLevel::new();
        level.set_block(at(3, 0, 0), block("stone"));
        level.set_block(at(6, 0, 0), block("stone"));
        let first_shown = Rc::new(Cell::new(0));
        let from = Rc::clone(&first_shown);
        level.block_filter = Some(Box::new(move |pos| pos.x >= from.get()));

        let look = || {
            let start = DVec3::new(0.5, 0.5, 0.5);
            let hit = RayTraceHelper::ray_trace_range(start, start + DVec3::X * 10.0, |pos| {
                if level.block_state(pos) == BlockState::default() {
                    return Vec::new();
                }
                vec![Aabb::new(DVec3::ZERO, DVec3::ONE)]
            })?;
            Some((hit.face.pos, hit.face.facing))
        };
        assert_eq!(look(), Some((at(3, 0, 0), Direction::West)));
        first_shown.set(4);
        assert_eq!(look(), Some((at(6, 0, 0), Direction::West)));
        first_shown.set(7);
        assert_eq!(look(), None);
    }
}
