//! `utils.data` — `BlockInfo`, `EntityInfo`, `ItemStackKey` and `BlockPosFace`.
//!
//! All four Java classes are wrappers around live game objects. This crate has no game, so each
//! object becomes the plain value Mojang's own codec would write for it, and the caller resolves
//! that against its registries:
//!
//! | Minecraft | Here |
//! |---|---|
//! | `BlockPos` | [`BlockPos`], glam's `IVec3`, which serialises as the same `[x, y, z]` |
//! | `Direction` | [`Direction`] |
//! | `BlockState` | [`BlockState`], a name and its properties |
//! | `ItemStack` | [`ItemStack`], an id, a count and its components |
//! | `CompoundTag`, a saved `BlockEntity` | [`CompoundTag`], the object half of [`serde_json::Value`] |
//! | `EntityType<?>` | its registry id, a `String` |
//!
//! [`BlockPos`] and [`Direction`] live here, rather than in a module of their own, because
//! [`BlockPosFace`] is the one Java class that pairs them. [`shape`](super::shape) and
//! [`ray`](super::ray) borrow them from here.
//!
//! # What is gone
//!
//! - `BlockInfo.fromBlock` / `fromBlockState` ask the block class whether it is an `EntityBlock` and
//!   build a throwaway entity to be sure. Only the registry knows that, so the caller sets
//!   [`BlockInfo::has_block_entity`].
//! - `BlockInfo.getItemStackForm(LevelReader, BlockPos)` calls `Block.getCloneItemStack`, which needs
//!   the level. The overload without one is [`BlockInfo::item_stack_form`].
//! - The setters, and `EntityInfo`'s `of` overloads: the fields are public.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use glam::{IVec3, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `net.minecraft.core.BlockPos`.
pub type BlockPos = IVec3;

/// `net.minecraft.nbt.CompoundTag`. A whole `Value` would also admit `5` as somebody's block entity.
pub type CompoundTag = Map<String, Value>;

/// `net.minecraft.core.Direction`, in the Java ordinal order. [`Direction::nearest`] breaks its ties
/// by that order. It is saved as its `getSerializedName`, `"north"`, also as the key of a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Direction {
    /// `Direction.values()`.
    pub const VALUES: [Direction; 6] = [
        Direction::Down,
        Direction::Up,
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
    ];

    /// `Direction.getNormal()`.
    pub const fn normal(self) -> IVec3 {
        match self {
            Direction::Down => IVec3::NEG_Y,
            Direction::Up => IVec3::Y,
            Direction::North => IVec3::NEG_Z,
            Direction::South => IVec3::Z,
            Direction::West => IVec3::NEG_X,
            Direction::East => IVec3::X,
        }
    }

    /// `Direction.getOpposite()`.
    pub const fn opposite(self) -> Self {
        match self {
            Direction::Down => Direction::Up,
            Direction::Up => Direction::Down,
            Direction::North => Direction::South,
            Direction::South => Direction::North,
            Direction::West => Direction::East,
            Direction::East => Direction::West,
        }
    }

    /// `Direction.getNearest(x, y, z)` — the face `vec` points at most directly. A vector pointing
    /// nowhere is `North`, as in Java.
    pub fn nearest(vec: Vec3) -> Self {
        let mut nearest = Direction::North;
        let mut best = 0.0;
        for direction in Self::VALUES {
            let alignment = vec.dot(direction.normal().as_vec3());
            if alignment > best {
                best = alignment;
                nearest = direction;
            }
        }
        nearest
    }
}

/// `data.BlockPosFace` — one face of one block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockPosFace {
    pub pos: BlockPos,
    pub facing: Direction,
}

/// `BlockState`, in the shape of its Mojang codec: `{"Name": …, "Properties": {…}}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BlockState {
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

impl BlockState {
    /// `Block.defaultBlockState()`, as far as it can be known here: the block with no property set.
    pub fn of(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            properties: BTreeMap::new(),
        }
    }
}

impl Default for BlockState {
    /// `Blocks.AIR`.
    fn default() -> Self {
        Self::of("minecraft:air")
    }
}

/// `ItemStack`, in the shape of its Mojang codec: `{"id": …, "count": …, "components": {…}}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemStack {
    pub id: String,
    #[serde(default = "one")]
    pub count: i32,
    /// Damage lives in here as `minecraft:damage`, as it does in the game.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub components: Map<String, Value>,
}

/// The count `ItemStack.CODEC` assumes when it is left out.
fn one() -> i32 {
    1
}

impl ItemStack {
    /// `new ItemStack(item, count)`.
    pub fn of(id: impl Into<String>, count: i32) -> Self {
        Self {
            id: id.into(),
            count,
            components: Map::new(),
        }
    }
}

/// `Consumer<BlockEntity>` — edits a block entity's saved data, there being no live entity to hand it.
pub type PostCreate = Rc<dyn Fn(&mut CompoundTag)>;

/// `data.BlockInfo` — a block to place, and what to do to its block entity once it is there.
///
/// `BlockInfo.EMPTY` is `BlockInfo::default()`, which is air.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BlockInfo {
    pub block_state: BlockState,
    /// Not saved. The Java field carries neither `@Persisted` nor `@Configurable`, so an info read
    /// back from disk says `false` there too.
    #[serde(skip)]
    pub has_block_entity: bool,
    /// Data merged over the block entity's own by [`BlockInfo::post_entity`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<CompoundTag>,
    /// The item this block is shown as, when that is not simply the block's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_stack: Option<ItemStack>,
    /// Runs last in [`BlockInfo::post_entity`]. Not saved.
    #[serde(skip)]
    pub post_create: Option<PostCreate>,
}

impl BlockInfo {
    /// `new BlockInfo(BlockState)`.
    pub fn of(block_state: BlockState) -> Self {
        Self {
            block_state,
            ..Self::default()
        }
    }

    /// `BlockInfo.postEntity` — applies [`BlockInfo::tag`] and then [`BlockInfo::post_create`] to a
    /// block entity's saved data.
    ///
    /// Returns whether anything changed, which is when the caller has to load the data back into the
    /// entity. Java makes the same comparison to skip a pointless `loadWithComponents`.
    pub fn post_entity(&self, entity: &mut CompoundTag) -> bool {
        let before = entity.clone();
        if let Some(tag) = &self.tag {
            merge_tag(entity, tag);
        }
        if let Some(post_create) = &self.post_create {
            post_create(entity);
        }
        *entity != before
    }

    /// `BlockInfo.getItemStackForm()`. Without an explicit stack this is one of the item sharing the
    /// block's id. `Block.asItem()` can disagree (wall torches, crops), and those need
    /// [`BlockInfo::item_stack`] set.
    pub fn item_stack_form(&self) -> ItemStack {
        self.item_stack
            .clone()
            .unwrap_or_else(|| ItemStack::of(self.block_state.name.as_str(), 1))
    }
}

/// `CompoundTag.merge` — compounds merge key by key, and anything else is replaced.
fn merge_tag(into: &mut CompoundTag, from: &CompoundTag) {
    for (key, value) in from {
        match (into.get_mut(key), value) {
            (Some(Value::Object(into)), Value::Object(value)) => merge_tag(into, value),
            _ => {
                into.insert(key.clone(), value.clone());
            }
        }
    }
}

/// `data.EntityInfo` — an entity to show, by network id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntityInfo {
    pub id: i32,
    /// The registry id of the `EntityType`.
    pub entity_type: Option<String>,
    pub tag: Option<CompoundTag>,
}

impl EntityInfo {
    /// `EntityInfo.of(int)`.
    pub fn of(id: i32) -> Self {
        Self {
            id,
            entity_type: None,
            tag: None,
        }
    }
}

/// `data.ItemStackKey` — a group of stacks as a map key, ignoring their counts and their order.
///
/// **Deviation.** Java calls two keys equal when they are the same length and every stack of one
/// occurs *somewhere* in the other. That makes `[a, a]` equal to `[a, b]` one way round and not the
/// other, and lets equal keys hash differently. `Eq` and `Hash` promise neither happens, so this
/// also compares how often each stack occurs. Keys without repeats behave exactly as in Java.
#[derive(Clone, Debug)]
pub struct ItemStackKey {
    stacks: Vec<ItemStack>,
}

impl ItemStackKey {
    /// `ItemStackKey.of` — every stack is taken as one item.
    pub fn of(stacks: impl IntoIterator<Item = ItemStack>) -> Self {
        Self {
            stacks: stacks
                .into_iter()
                .map(|stack| ItemStack { count: 1, ..stack })
                .collect(),
        }
    }

    /// `ItemStackKey.getItemStack()`, in the order they were given.
    pub fn item_stacks(&self) -> &[ItemStack] {
        &self.stacks
    }

    fn occurrences(&self, stack: &ItemStack) -> usize {
        self.stacks.iter().filter(|other| *other == stack).count()
    }
}

impl PartialEq for ItemStackKey {
    fn eq(&self, other: &Self) -> bool {
        self.stacks.len() == other.stacks.len()
            && self
                .stacks
                .iter()
                .all(|stack| self.occurrences(stack) == other.occurrences(stack))
    }
}

impl Eq for ItemStackKey {}

impl Hash for ItemStackKey {
    /// A sum over the stacks, as Java's is, so that the order cannot show.
    fn hash<H: Hasher>(&self, state: &mut H) {
        let sum = self.stacks.iter().fold(0u64, |sum, stack| {
            let mut hasher = DefaultHasher::new();
            stack.hash(&mut hasher);
            sum.wrapping_add(hasher.finish())
        });
        state.write_u64(sum);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn compound(value: Value) -> CompoundTag {
        serde_json::from_value(value).unwrap()
    }

    fn hash_of(key: &ItemStackKey) -> u64 {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn the_nearest_direction_follows_the_longest_component() {
        assert_eq!(
            Direction::nearest(Vec3::new(0.2, -0.9, 0.3)),
            Direction::Down
        );
        assert_eq!(
            Direction::nearest(Vec3::new(5.0, 1.0, -4.0)),
            Direction::East
        );
        // Up precedes south and east in the ordinal order, so it takes a three-way tie.
        assert_eq!(Direction::nearest(Vec3::ONE), Direction::Up);
        assert_eq!(Direction::nearest(Vec3::ZERO), Direction::North);
        assert_eq!(Direction::nearest(Vec3::NAN), Direction::North);
    }

    #[test]
    fn opposite_faces_point_opposite_ways() {
        for direction in Direction::VALUES {
            assert_eq!(direction.opposite().normal(), -direction.normal());
        }
    }

    #[test]
    fn a_block_info_saves_what_java_persists() {
        let mut state = BlockState::of("minecraft:furnace");
        state.properties.insert("lit".into(), "true".into());
        let info = BlockInfo {
            has_block_entity: true,
            tag: Some(compound(json!({"BurnTime": 20}))),
            ..BlockInfo::of(state.clone())
        };

        let saved = serde_json::to_value(&info).unwrap();
        assert_eq!(
            saved,
            json!({
                "blockState": {"Name": "minecraft:furnace", "Properties": {"lit": "true"}},
                "tag": {"BurnTime": 20},
            })
        );

        let loaded: BlockInfo = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.block_state, state);
        assert_eq!(loaded.tag, info.tag);
        assert!(!loaded.has_block_entity, "Java does not persist it either");
    }

    #[test]
    fn missing_fields_fall_back_to_the_empty_info() {
        let info: BlockInfo = serde_json::from_str("{}").unwrap();
        assert_eq!(info.block_state.name, "minecraft:air");
        assert!(info.tag.is_none() && info.item_stack.is_none());
        assert!(serde_json::from_str::<BlockInfo>(r#"{"tag": 5}"#).is_err());

        let stack: ItemStack = serde_json::from_str(r#"{"id": "minecraft:stone"}"#).unwrap();
        assert_eq!(stack, ItemStack::of("minecraft:stone", 1));
    }

    #[test]
    fn post_entity_merges_nested_compounds_and_replaces_the_rest() {
        let info = BlockInfo {
            tag: Some(compound(
                json!({"lock": {"key": "gold"}, "items": [3], "added": 1}),
            )),
            ..BlockInfo::default()
        };
        let mut entity =
            compound(json!({"lock": {"key": "iron", "owner": "a"}, "items": [1, 2], "kept": 9}));

        assert!(info.post_entity(&mut entity));
        assert_eq!(
            entity,
            compound(
                json!({"lock": {"key": "gold", "owner": "a"}, "items": [3], "added": 1, "kept": 9})
            )
        );
        // The tag is already in there now, so there is nothing to load back.
        assert!(!info.post_entity(&mut entity));
    }

    #[test]
    fn post_create_sees_the_merged_data() {
        let info = BlockInfo {
            tag: Some(compound(json!({"count": 4}))),
            post_create: Some(Rc::new(|entity| {
                let doubled = entity["count"].as_i64().unwrap() * 2;
                entity.insert("doubled".into(), json!(doubled));
            })),
            ..BlockInfo::default()
        };
        let mut entity = CompoundTag::new();
        assert!(info.post_entity(&mut entity));
        assert_eq!(entity, compound(json!({"count": 4, "doubled": 8})));
    }

    #[test]
    fn the_item_form_prefers_the_explicit_stack() {
        let mut info = BlockInfo::of(BlockState::of("minecraft:wall_torch"));
        assert_eq!(
            info.item_stack_form(),
            ItemStack::of("minecraft:wall_torch", 1)
        );
        info.item_stack = Some(ItemStack::of("minecraft:torch", 3));
        assert_eq!(info.item_stack_form(), ItemStack::of("minecraft:torch", 3));
    }

    #[test]
    fn a_stack_key_ignores_count_and_order() {
        let stone = ItemStack::of("minecraft:stone", 64);
        let dirt = ItemStack::of("minecraft:dirt", 5);
        let key = ItemStackKey::of([stone.clone(), dirt.clone()]);
        let swapped = ItemStackKey::of([ItemStack::of("minecraft:dirt", 1), stone.clone()]);
        assert_eq!(key, swapped);
        assert_eq!(hash_of(&key), hash_of(&swapped));
        assert_eq!(key.item_stacks()[0], ItemStack::of("minecraft:stone", 1));
        assert_ne!(key, ItemStackKey::of([stone]));
    }

    #[test]
    fn a_stack_key_tells_components_and_repeats_apart() {
        let plain = ItemStack::of("minecraft:bow", 1);
        let mut worn = plain.clone();
        worn.components.insert("minecraft:damage".into(), json!(7));
        assert_ne!(
            ItemStackKey::of([plain.clone()]),
            ItemStackKey::of([worn.clone()])
        );

        // Java calls these equal from one side only.
        let twice = ItemStackKey::of([plain.clone(), plain.clone()]);
        let mixed = ItemStackKey::of([plain, worn]);
        assert_ne!(twice, mixed);
        assert_ne!(mixed, twice);
    }
}
