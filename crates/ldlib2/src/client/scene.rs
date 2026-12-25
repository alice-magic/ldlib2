//! `client.scene` — a [`Scene`] as a list of what to draw.
//!
//! # A pass, and who draws it
//!
//! `WorldSceneRenderer` sets up a camera, draws the blocks, their entities and the particles, and puts back what
//! it changed. All that a device is told by it is a [`ScenePass`]: a target of its own, two matrices, and what
//! is in it, in an [`ORDER`]. `mod-ldlib2` draws the pass on an image of that name, before the UI, and to the UI
//! the scene is a picture: [`Material::Image`](crate::gui::ui::rendering::batch::Material::Image). That is
//! `FBOWorldSceneRenderer`. `ImmediateWorldSceneRenderer` draws straight into the UI instead, and most of it is
//! about where in the window that is.
//!
//! So nothing has to be put back, either. A `RenderTargetScope` remembers which target was bound. A pass says
//! which it is for, as every step of a [`DrawList`](crate::gui::ui::rendering::batch::DrawList) does.
//!
//! What a block *looks* like is the game's, and so is making buffers of it. How that is spread over frames,
//! which is half of the Java class, is [`SceneCompile`].
//!
//! # What was dropped
//!
//! - Compiling on another thread, and all that keeps the two apart. The host has the blocks of a pass, and can
//!   hand a [`SceneCompile`] to a thread: it borrows nothing.
//! - `ISceneBlockRenderHook` and `ISceneEntityRenderHook`, which change the state of the device between draws.
//!   Whoever draws the pass knows what it is drawing.
//! - `CameraEntity`. A [`SceneCamera`] is a camera without being an entity.
//! - Looking up what is under the pointer by the depth of a pixel: see [`Scene`].
//! - `utils.glu`. What is used of it is [`ScenePass::project`] and [`ScenePass::unproject`].

use std::collections::VecDeque;

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::editor::ui::scene::shapes::SceneItem;
use crate::gui::ui::elements::scene::{Scene, SceneCamera, SceneMark};
use crate::math::Size;
use crate::utils::ColorUtils;
use crate::utils::data::{BlockPos, BlockState, Direction, EntityInfo};

/// How much larger than a block the box over it is.
const OVERLAY_SCALE: f32 = 1.01;
/// How wide a border on a face is, and how far in front of it.
const BORDER: (f32, f32) = (1.0 / 16.0, 0.001);

/// `RenderType.chunkBufferLayers` — what the triangles of a block are drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderLayer {
    /// `solid`.
    Solid,
    /// `cutoutMipped`.
    CutoutMipped,
    /// `cutout`.
    Cutout,
    /// `translucent`. It mixes with what is behind it, and does not hide what comes after.
    Translucent,
    /// `tripwire`.
    Tripwire,
}

impl RenderLayer {
    /// All of them, in order.
    pub const ALL: [Self; 5] = [
        Self::Solid,
        Self::CutoutMipped,
        Self::Cutout,
        Self::Translucent,
        Self::Tripwire,
    ];
}

/// One thing to draw of a [`ScenePass`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneStep {
    /// The triangles of the blocks that are in this layer.
    Blocks(RenderLayer),
    /// `renderTESR` — what the entities of the blocks draw.
    BlockEntities,
    /// `renderEntities`.
    Entities,
    /// `ParticleManager.render`.
    Particles {
        /// `isTranslucent`.
        is_translucent: bool,
    },
    /// [`ScenePass::items`].
    Items,
}

/// `drawWorld` — what comes after what. What is seen through comes last, or there would be nothing behind it.
pub const ORDER: [SceneStep; 10] = [
    SceneStep::Blocks(RenderLayer::Solid),
    SceneStep::Blocks(RenderLayer::CutoutMipped),
    SceneStep::Blocks(RenderLayer::Cutout),
    SceneStep::BlockEntities,
    SceneStep::Particles {
        is_translucent: false,
    },
    SceneStep::Blocks(RenderLayer::Translucent),
    SceneStep::Blocks(RenderLayer::Tripwire),
    SceneStep::Entities,
    SceneStep::Particles {
        is_translucent: true,
    },
    SceneStep::Items,
];

/// `WorldSceneRenderer`, for one frame. See [the module](self).
#[derive(Clone, Debug, PartialEq)]
pub struct ScenePass {
    /// The image it is drawn on, all of which is made transparent first.
    pub target: String,
    /// How large that is, in pixels.
    pub size: Size,
    /// `eyePos`.
    pub eye: Vec3,
    /// The model view matrix.
    pub view: Mat4,
    /// The projection, with a depth from -1 to 1.
    pub projection: Mat4,
    /// `renderedBlocksMap`.
    pub blocks: Vec<(BlockPos, BlockState)>,
    /// `getAllRenderedEntities`.
    pub entities: Vec<EntityInfo>,
    /// `afterWorldRender` — the marks on the blocks, and what a scene editor has in it.
    pub items: Vec<SceneItem>,
}

impl ScenePass {
    /// `setupCamera` — of what is in `scene` now. `None` when there is no pixel to draw it on.
    pub fn new(target: impl Into<String>, size: Size, scene: &Scene) -> Option<Self> {
        if size.width <= 0 || size.height <= 0 {
            return None;
        }
        let camera = scene.camera();
        let room = Vec2::new(size.width as f32, size.height as f32);
        Some(Self {
            target: target.into(),
            size,
            eye: camera.eye(),
            view: camera.view(),
            projection: camera.projection(room),
            blocks: scene.blocks(),
            entities: scene.level().borrow().entities().to_vec(),
            items: scene.marks().into_iter().map(mark).collect(),
        })
    }

    /// `gluProject` — where on the image a point is, in pixels from the corner up left, and how deep, from 0 to
    /// 1. `None` for one beside or behind the eye.
    pub fn project(&self, point: Vec3) -> Option<Vec3> {
        let clip = self.projection * self.view * point.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let part = clip.truncate() / clip.w * Vec3::new(0.5, -0.5, 0.5) + 0.5;
        let size = Vec3::new(self.size.width as f32, self.size.height as f32, 1.0);
        Some(part * size)
    }

    /// `gluUnProject` — the other way round.
    pub fn unproject(&self, at: Vec3) -> Option<Vec3> {
        let size = Vec3::new(self.size.width as f32, self.size.height as f32, 1.0);
        let clip = (at / size - 0.5) * Vec3::new(2.0, -2.0, 2.0);
        let point = (self.projection * self.view).inverse() * clip.extend(1.0);
        let point = point.truncate() / point.w;
        point.is_finite().then_some(point)
    }
}

/// `renderBlockOverLay` and `drawFacingBorder`.
fn mark(mark: SceneMark) -> SceneItem {
    let (points, color) = match mark {
        SceneMark::Block(pos, color) => {
            let middle = pos.as_vec3() + 0.5;
            let half = Vec3::splat(OVERLAY_SCALE / 2.0);
            let sides = Direction::VALUES.map(|side| {
                let [out, right, down] = axes(side);
                let corner = |x: f32, y: f32| middle + (out + right * x + down * y) * half;
                quad([
                    corner(-1.0, 1.0),
                    corner(1.0, 1.0),
                    corner(1.0, -1.0),
                    corner(-1.0, -1.0),
                ])
            });
            (sides.concat(), color)
        }
        SceneMark::Border(face, color) => {
            let [out, right, down] = axes(face.facing);
            let middle = face.pos.as_vec3() + 0.5 + out * (0.5 + BORDER.1);
            let bar = |(left, top): (f32, f32), (width, height): (f32, f32)| {
                let at = |x: f32, y: f32| middle + right * (x - 0.5) + down * (y - 0.5);
                quad([
                    at(left, top + height),
                    at(left + width, top + height),
                    at(left + width, top),
                    at(left, top),
                ])
            };
            let (edge, far) = (BORDER.0, 1.0 - BORDER.0);
            let bars = [
                bar((0.0, 0.0), (1.0, edge)),
                bar((0.0, far), (1.0, edge)),
                bar((0.0, edge), (edge, far - edge)),
                bar((far, edge), (edge, far - edge)),
            ];
            (bars.concat(), color)
        }
    };
    SceneItem::Faces {
        points,
        color: ColorUtils::to_vec4(color),
        is_on_top: true,
    }
}

/// Out of a side of a block, and right and down on it.
fn axes(side: Direction) -> [Vec3; 3] {
    let out = side.normal().as_vec3();
    let down = if out.y == 0.0 { Vec3::NEG_Y } else { Vec3::Z };
    [out, out.cross(down), down]
}

fn quad([a, b, c, d]: [Vec3; 4]) -> [Vec3; 6] {
    [a, b, c, c, d, a]
}

/// `MeshDataSorter` — the order to draw shapes of `N` corners each in, so that what is seen through is drawn
/// after what is behind it: for each the indices of its corners, the farthest from `eye` first. Points that make
/// no whole shape are left out.
pub fn back_to_front<const N: usize>(points: &[Vec3], eye: Vec3) -> Vec<[usize; N]> {
    let shapes = points.as_chunks::<N>().0.iter().enumerate();
    let mut shapes: Vec<(f32, usize)> = shapes
        .map(|(index, corners)| {
            let middle = corners.iter().sum::<Vec3>() / N as f32;
            (middle.distance_squared(eye), index)
        })
        .collect();
    shapes.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    let corners = |(_, index): (f32, usize)| std::array::from_fn(|corner| index * N + corner);
    shapes.into_iter().map(corners).collect()
}

// ---- compiling ----

/// What [`SceneCompile::advance`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileStep {
    /// `renderSingleBlock` — add what this block has in this layer to the layer's buffer.
    Block(RenderLayer, BlockPos),
    /// `finalizeSyncLayer` — there is no more in it.
    LayerDone(RenderLayer),
    /// Whether there is something to draw here in every frame: `tileEntities`.
    BlockEntity(BlockPos),
}

/// `SyncCompileState` — making the buffers of a large scene, a few blocks in each frame. Java's `CacheState`
/// is whether there is one of these, and dropping it is `cancelCompile`.
#[derive(Clone, Debug)]
pub struct SceneCompile {
    blocks: Vec<BlockPos>,
    /// How many steps were taken: for every layer all blocks and its end, and then all blocks once more.
    at: usize,
}

impl SceneCompile {
    /// `startSyncCompile`.
    pub fn new(blocks: impl IntoIterator<Item = BlockPos>) -> Self {
        Self {
            blocks: blocks.into_iter().collect(),
            at: 0,
        }
    }

    fn steps(&self) -> usize {
        RenderLayer::ALL.len() * (self.blocks.len() + 1) + self.blocks.len()
    }

    fn step(&self) -> Option<CompileStep> {
        let (layer, block) = (
            self.at / (self.blocks.len() + 1),
            self.at % (self.blocks.len() + 1),
        );
        let block = self.blocks.get(block).copied();
        match (RenderLayer::ALL.get(layer), block) {
            (Some(layer), Some(block)) => Some(CompileStep::Block(*layer, block)),
            (Some(layer), None) => Some(CompileStep::LayerDone(*layer)),
            (None, block) => block.map(CompileStep::BlockEntity),
        }
    }

    /// `tickSyncCompile` — goes on until so many steps were taken or `is_time_up` says so, but for one step at
    /// least. True when it is done.
    pub fn advance(
        &mut self,
        most: usize,
        mut is_time_up: impl FnMut() -> bool,
        mut run: impl FnMut(CompileStep),
    ) -> bool {
        for _ in 0..most.max(1) {
            let Some(step) = self.step() else {
                break;
            };
            run(step);
            self.at += 1;
            if is_time_up() {
                break;
            }
        }
        self.step().is_none()
    }

    /// `getCompileProgress`, from 0 to 1.
    pub fn progress(&self) -> f32 {
        self.at as f32 / self.steps() as f32
    }
}

// ---- particles ----

/// `ParticleRenderType`, in the order they are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ParticleLayer {
    /// `TERRAIN_SHEET`.
    Terrain,
    /// `PARTICLE_SHEET_OPAQUE`.
    Opaque,
    /// `PARTICLE_SHEET_LIT`.
    Lit,
    /// `PARTICLE_SHEET_TRANSLUCENT`.
    Translucent,
    /// `CUSTOM`.
    Custom,
    /// `NO_RENDER` — it only does something in every tick.
    Hidden,
}

/// `Particle`.
pub trait Particle {
    /// `getRenderType`.
    fn layer(&self) -> ParticleLayer;

    /// `isTranslucent` — whether it is drawn after the blocks that are.
    fn is_translucent(&self) -> bool {
        self.layer() != ParticleLayer::Opaque
    }

    /// `tick`. False once it is not `isAlive`.
    fn tick(&mut self) -> bool;

    /// `render` — turned to the camera, as far as it is flat.
    fn items(&self, camera: &SceneCamera, partial_tick: f32) -> Vec<SceneItem>;
}

/// `ParticleManager` — the particles of a scene.
#[derive(Default)]
pub struct Particles {
    waiting: VecDeque<Box<dyn Particle>>,
    all: Vec<Box<dyn Particle>>,
}

impl Particles {
    /// `addParticle` — it is there from the next tick on. A particle that adds others does so while all are
    /// ticked.
    pub fn add(&mut self, particle: Box<dyn Particle>) {
        self.waiting.push_back(particle);
    }

    /// `getParticleAmount`.
    pub fn len(&self) -> usize {
        self.waiting.len() + self.all.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `clearAllParticles`.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// `tick`.
    pub fn tick(&mut self) {
        self.all.retain_mut(|particle| particle.tick());
        self.all.extend(self.waiting.drain(..));
        self.all.sort_by_key(|particle| particle.layer());
    }

    /// `render` — those of one of the two [`SceneStep::Particles`], layer by layer.
    pub fn items(
        &self,
        camera: &SceneCamera,
        partial_tick: f32,
        is_translucent: bool,
    ) -> Vec<SceneItem> {
        let seen = self.all.iter().filter(|particle| {
            particle.layer() != ParticleLayer::Hidden && particle.is_translucent() == is_translucent
        });
        seen.flat_map(|particle| particle.items(camera, partial_tick))
            .collect()
    }
}

/// `drawCubeFrame` — the twelve edges of a box, two points each.
pub fn box_edges(min: Vec3, max: Vec3) -> Vec<Vec3> {
    let corner = |bits: usize| {
        let at = |axis: usize| {
            if bits >> axis & 1 == 0 {
                min[axis]
            } else {
                max[axis]
            }
        };
        Vec3::new(at(0), at(1), at(2))
    };
    let edges = (0..3).flat_map(|axis| (0..8).map(move |bits| (axis, bits)));
    let edges = edges.filter(|(axis, bits)| bits >> axis & 1 == 0);
    edges
        .flat_map(|(axis, bits)| [corner(bits), corner(bits | 1 << axis)])
        .collect()
}

/// `drawCubeFace` with `shade` — a box as the game lights one: a colour for each pair of sides.
pub fn shaded_box(min: Vec3, max: Vec3, color: Vec4) -> Vec<SceneItem> {
    let (middle, half) = ((min + max) / 2.0, (max - min) / 2.0);
    let sides = Direction::VALUES.into_iter().filter(|side| {
        // One that is flat has two sides.
        let across = Vec3::ONE - side.normal().as_vec3().abs();
        (half * across + (Vec3::ONE - across))
            .cmpgt(Vec3::ZERO)
            .all()
    });
    let items = sides.map(|side| {
        let [out, right, down] = axes(side);
        let corner = |x: f32, y: f32| middle + (out + right * x + down * y) * half;
        let light = match side {
            Direction::Up => 1.0,
            Direction::Down => 0.5,
            Direction::North | Direction::South => 0.8,
            Direction::West | Direction::East => 0.6,
        };
        SceneItem::Faces {
            points: quad([
                corner(-1.0, 1.0),
                corner(1.0, 1.0),
                corner(1.0, -1.0),
                corner(-1.0, -1.0),
            ])
            .to_vec(),
            color: (color.truncate() * light).extend(color.w),
            is_on_top: false,
        }
    });
    items.collect()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::utils::data::BlockPosFace;
    use crate::utils::virtual_level::VirtualLevel;

    const STONE: &str = "minecraft:stone";

    fn pass(bench: &Bench, size: Size) -> Option<ScenePass> {
        let element = bench.tools.element(Scene::new(&bench.tools));
        let scene = of::<Scene>(&element);
        let mut level = VirtualLevel::new();
        level.set_block(BlockPos::ZERO, BlockState::of(STONE));
        level.set_block(BlockPos::X, BlockState::of(STONE));
        level.add_entity(EntityInfo::of(7));
        scene.set_level(&Rc::new(RefCell::new(level)));
        scene.show([BlockPos::ZERO, BlockPos::Y], true);
        ScenePass::new("test", size, scene)
    }

    #[test]
    fn a_pass_has_what_the_scene_shows_and_the_way_there_and_back() {
        let bench = Bench::new();
        let pass_ = pass(&bench, Size::of(200, 100)).unwrap();
        let blocks: Vec<_> = pass_.blocks.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(blocks, [BlockPos::ZERO], "one is not shown, and one is air");
        assert_eq!((pass_.entities.len(), pass_.items.len()), (1, 0));

        // What is looked at is in the middle.
        let middle = pass_.project(Vec3::new(0.5, 1.0, 0.5)).unwrap();
        assert!(middle.truncate().abs_diff_eq(Vec2::new(100.0, 50.0), 1e-3));
        let above = pass_.project(Vec3::new(0.5, 1.5, 0.5)).unwrap();
        assert!(above.y < middle.y, "up is up");
        for point in [Vec3::ZERO, Vec3::new(1.0, 2.0, 0.25)] {
            let at = pass_.project(point).unwrap();
            assert!(pass_.unproject(at).unwrap().abs_diff_eq(point, 1e-2));
        }
        let behind = pass_.eye + (pass_.eye - Vec3::new(0.5, 1.0, 0.5));
        assert_eq!(pass_.project(behind), None);
        assert_eq!(pass_.project(pass_.eye), None);

        for size in [Size::of(0, 10), Size::of(10, -1)] {
            assert_eq!(pass(&bench, size), None);
        }
    }

    #[test]
    fn marks_are_boxes_in_front_of_what_they_are_on() {
        let bounds = |item: SceneItem| match item {
            SceneItem::Faces {
                points,
                color,
                is_on_top: true,
            } => {
                let min = points.iter().copied().fold(Vec3::INFINITY, Vec3::min);
                let max = points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
                (points.len(), min, max, color)
            }
            other => panic!("{other:?}"),
        };
        let red = 0xffff_0000_u32 as i32;
        let (count, min, max, color) = bounds(mark(SceneMark::Block(BlockPos::X, red)));
        assert_eq!((count, color), (36, Vec4::new(1.0, 0.0, 0.0, 1.0)));
        assert!(min.abs_diff_eq(Vec3::new(0.995, -0.005, -0.005), 1e-5));
        assert!(max.abs_diff_eq(Vec3::new(2.005, 1.005, 1.005), 1e-5));
        for facing in Direction::VALUES {
            let face = BlockPosFace {
                pos: BlockPos::ZERO,
                facing,
            };
            let (count, min, max, _) = bounds(mark(SceneMark::Border(face, red)));
            let normal = facing.normal().as_vec3();
            assert_eq!(count, 24);
            let depth = (max - min).dot(normal.abs());
            let front = ((min + max) / 2.0 - 0.5).dot(normal);
            assert!(
                depth.abs() < 1e-6 && (front - 0.501).abs() < 1e-5,
                "{facing:?}"
            );
            let area = (max - min) + normal.abs();
            assert!(area.abs_diff_eq(Vec3::ONE, 1e-5));
        }
    }

    #[test]
    fn what_is_seen_through_is_drawn_from_behind() {
        let shape = |z: f32| [Vec3::new(0.0, 0.0, z), Vec3::X.with_z(z), Vec3::Y.with_z(z)];
        let mut points = [shape(1.0), shape(5.0), shape(3.0)].concat();
        points.push(Vec3::ZERO);
        let order = back_to_front::<3>(&points, Vec3::ZERO);
        assert_eq!(order, [[3, 4, 5], [6, 7, 8], [0, 1, 2]]);
        let order = back_to_front::<3>(&points, Vec3::Z * 9.0);
        assert_eq!(order[0], [0, 1, 2]);
        assert!(back_to_front::<4>(&points[..3], Vec3::ZERO).is_empty());
    }

    #[test]
    fn a_large_scene_is_compiled_a_bit_at_a_time() {
        let blocks = [BlockPos::ZERO, BlockPos::X];
        let mut compile = SceneCompile::new(blocks);
        let mut steps = Vec::new();
        let mut frames = 0;
        while !compile.advance(4, || false, |step| steps.push(step)) {
            frames += 1;
            assert!(compile.progress() < 1.0);
        }
        assert_eq!((frames, steps.len(), compile.progress()), (4, 17, 1.0));
        assert_eq!(
            steps[..4],
            [
                CompileStep::Block(RenderLayer::Solid, BlockPos::ZERO),
                CompileStep::Block(RenderLayer::Solid, BlockPos::X),
                CompileStep::LayerDone(RenderLayer::Solid),
                CompileStep::Block(RenderLayer::CutoutMipped, BlockPos::ZERO),
            ]
        );
        assert_eq!(steps[15..], blocks.map(CompileStep::BlockEntity));
        assert!(compile.advance(4, || false, |_| panic!("it is done")));

        // It gets somewhere even without any time.
        let mut compile = SceneCompile::new(blocks);
        let count = Cell::new(0);
        assert!(!compile.advance(100, || true, |_| count.set(count.get() + 1)));
        assert_eq!(count.get(), 1);
        let mut empty = SceneCompile::new([]);
        assert!(empty.advance(100, || false, |_| {}));
        assert_eq!(empty.progress(), 1.0);
    }

    struct Spark {
        layer: ParticleLayer,
        ticks: usize,
    }

    impl Particle for Spark {
        fn layer(&self) -> ParticleLayer {
            self.layer
        }

        fn tick(&mut self) -> bool {
            self.ticks = self.ticks.saturating_sub(1);
            self.ticks > 0
        }

        fn items(&self, _: &SceneCamera, _: f32) -> Vec<SceneItem> {
            vec![SceneItem::Lines {
                points: vec![Vec3::splat(self.ticks as f32)],
                color: Vec4::ONE,
                is_on_top: false,
            }]
        }
    }

    #[test]
    fn particles_live_as_long_as_they_say_and_are_drawn_by_layer() {
        let mut particles = Particles::default();
        for (layer, ticks) in [
            (ParticleLayer::Translucent, 1),
            (ParticleLayer::Opaque, 2),
            (ParticleLayer::Hidden, 9),
            (ParticleLayer::Terrain, 3),
        ] {
            particles.add(Box::new(Spark { layer, ticks }));
        }
        let camera = SceneCamera::default();
        let drawn = |particles: &Particles, is_translucent| {
            let items = particles.items(&camera, 0.0, is_translucent);
            let ticks = items.into_iter().map(|item| match item {
                SceneItem::Lines { points, .. } => points[0].x,
                other => panic!("{other:?}"),
            });
            ticks.collect::<Vec<_>>()
        };
        assert_eq!((particles.len(), drawn(&particles, true)), (4, vec![]));
        particles.tick();
        assert_eq!(drawn(&particles, true), [3.0, 1.0]);
        assert_eq!(drawn(&particles, false), [2.0]);
        particles.tick();
        assert_eq!((drawn(&particles, true), particles.len()), (vec![2.0], 3));
        particles.clear();
        assert!(particles.is_empty());
    }

    #[test]
    fn a_box_has_twelve_edges_and_is_darker_below() {
        let (min, max) = (Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0));
        let edges = box_edges(min, max);
        let (lengths, _) = edges.as_chunks::<2>();
        let mut lengths: Vec<_> = lengths.iter().map(|[a, b]| a.distance(*b)).collect();
        lengths.sort_by(f32::total_cmp);
        assert_eq!(lengths, [[1.0; 4], [2.0; 4], [3.0; 4]].concat());

        let sides = shaded_box(min, max, Vec4::ONE);
        let lights = sides.iter().map(|side| match side {
            SceneItem::Faces { color, .. } => color.x,
            other => panic!("{other:?}"),
        });
        assert_eq!(lights.collect::<Vec<_>>(), [0.5, 1.0, 0.8, 0.8, 0.6, 0.6]);
        let flat = shaded_box(min, max.with_y(0.0), Vec4::ONE);
        assert_eq!(flat.len(), 2, "a sheet has an upper and a lower side");
    }
}
